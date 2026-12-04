mod adapters;
mod block_watcher;
mod common;
mod config;
mod constants;
mod core;
mod db;
mod watchlists;
mod helpers;

use adapters::{
    aave_bootstrap_adapter::AaveBootstrapAdapter,
    aave_protocol_adapter::AaveProtocolAdapter,
    flash_liquidator_adapter::FlashLiquidatorAdapter,
    morpho_bootstrap_adapter::MorphoBootstrapAdapter,
    morpho_protocol_adapter::MorphoProtocolAdapter,
    revm_simulation_adapter::RevmSimulator,
    uniswap_v3_adapter::UniswapV3Adapter,
    sqlite_history_adapter::SqliteHistoryAdapter
};
use core::{
    services::{bootstrap_executor::BootstrapExecutor, liquidation_engine::PipelineEngine},
    types::{LiqPayload, AdminCmd}
};
use ports::{Bootstrap, LendingProtocolReader};
use std::{fs, path::Path, sync::Arc};

use ethers::{
    middleware::{NonceManagerMiddleware, SignerMiddleware},
    providers::{Http, Provider, Ws},
    signers::Signer,
};
use tokio::sync::{broadcast, mpsc, watch};
use url::Url;

use config::Config;

pub use helpers::unravel_errors;

use crate::common::{
    fetch_contracts, fetch_watchlists, start_aave_watchlist_updater, start_block_watcher,
    start_liq_data_extractor, start_morpho_watchlist_updater, start_pipeline_engine,
    start_profit_distributor, start_protocol_scanner, start_watchlist_pruner, start_block_sync_worker,
    task_manager::shutdown_all_tasks,
};

use alloy::providers::{Provider as AlloyProvider, ProviderBuilder};

pub async fn start_liquidation_engine() -> errors::Result<()> {
    // 1. WebSocket Client: High-speed block headers & state streaming (BlockWatcher)
    let ws = Ws::connect(constants::RPC_URL.as_str()).await?;
    let ws_client = Arc::new(Provider::new(ws));

    // 2. HTTP Client: Execution & State Querying (Bootstraps, Engines, Executors)
    let http = Http::new(Url::parse(&*constants::RPC_URL_HTTP)?);
    let http_client = Arc::new(SignerMiddleware::new(
        NonceManagerMiddleware::new(Arc::new(Provider::new(http)), constants::WALLET.address()),
        constants::WALLET.clone(),
    ));

    let alloy_provider: Arc<_> = Arc::new(
        ProviderBuilder::new().connect(constants::RPC_URL_HTTP.as_str()).await?
    );

    let start_block = alloy_provider.get_block_number().await?;

    let initial_snapshot = simulation::create_snapshot(
       (*alloy_provider).clone(),
        start_block
    ).await?;

    // --- Communication Channels ---
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let (block_tx, block_rx) = broadcast::channel::<u64>(64);

    // Command channels for watchlist management
    let (aave_tx, aave_rx) = mpsc::channel::<AdminCmd>(64);
    let (morpho_tx, morpho_rx) = mpsc::channel::<AdminCmd>(64);

    // --- Database Setup ---
    if let Some(parent) = Path::new(constants::SLED_PATH).parent() {
        if !parent.exists() {
            tracing::info!("Creating database directory at {:?}", parent);
            fs::create_dir_all(parent)?;
        }
    }
    let sled_db = Arc::new(sled::open(constants::SLED_PATH)?);
    let sqlite_pool = db::connect(&*constants::DATABASE_URL).await?;

    // --- Setup Contracts & Watchlists ---
    let contracts = fetch_contracts(http_client.clone())?;
    let w_lists = fetch_watchlists(sled_db)?;

    // Shared reference to flash liquidator contract
    let flash_liq_contract = Arc::new(contracts.flash_liq.clone());

    // --- Bootstraps (Using HTTP Client) ---
    let bootstrapers: Vec<Arc<dyn Bootstrap>> = vec![
        Arc::new(AaveBootstrapAdapter::new(
            contracts.aave.clone(),
            w_lists.aave_watchlist.clone(),
            w_lists.bootstrap_state.clone(),
            http_client.clone(),
        )),
        Arc::new(MorphoBootstrapAdapter::new(
            contracts.morpho.clone(),
            w_lists.morpho_watchlist.clone(),
            w_lists.bootstrap_state.clone(),
            http_client.clone(),
        )),
    ];

    tracing::info!("Running protocol bootstraps...");
    BootstrapExecutor { bootstrapers }.run_all().await?;

    // --- Adapters & Core Engine ---
    let liquidator = Arc::new(
        FlashLiquidatorAdapter::new(flash_liq_contract.clone())
    );

    let history_repository = Arc::new(
        SqliteHistoryAdapter::new(sqlite_pool)
    );

    let mut aave_config = config::AaveConfig::load()?;
    aave_config
        .populate_vdebt_tokens(http_client.clone())
        .await?;

    let aave_config = Arc::new(aave_config);
    let morpho_config = Arc::new(config::MorphoConfig::load()?);

    let aave_protocol_reader = AaveProtocolAdapter::new(
        contracts.aave.clone(),
        contracts.aave_oracle.clone(),
        w_lists.aave_watchlist.clone(),
        contracts.ui_pool_data_provider.clone(),
        http_client.clone(),
        (*aave_config).clone(),
    );

    let morpho_protocol_reader = MorphoProtocolAdapter::new(
        contracts.morpho.clone(),
        w_lists.morpho_watchlist.clone(),
        http_client.clone(),
        (*morpho_config).clone(),
    );

    let protocol_readers: Vec<Arc<dyn LendingProtocolReader + Send + Sync>> = vec![
        Arc::new(aave_protocol_reader),
        Arc::new(morpho_protocol_reader),
    ];

    // Direct Uniswap V3 On-Chain Quoting (Zero 429 API rate limits)
    let dex_finder = Arc::new(UniswapV3Adapter::new(
        contracts.quoter.clone(),
        contracts.swaper.clone(),
        contracts.multi_call.clone()
    ));

    let simulator = Arc::new(RevmSimulator::new(
        initial_snapshot, constants::CHAIN_ID)
    );

    // --- Pipeline & Scanner Channels ---
    let (payload_tx, payload_rx) = mpsc::channel::<LiqPayload>(200);
    let pipeline_engine = Arc::new(PipelineEngine::new(
        dex_finder,
        simulator.clone(),
        liquidator,
        http_client.clone()

    ));

    start_pipeline_engine(
        pipeline_engine,
        payload_rx,
        shutdown_rx.clone(),
        constants::CONCURRENCY_LIMIT

    ).await?;

    // --- Protocol Scanner (Candidate Discovery) ---
    start_protocol_scanner(
        protocol_readers,
        payload_tx,
        http_client.clone(),
        block_rx.resubscribe(),
        shutdown_rx.clone(),
    )
    .await?;

    // --- Spawn Background Services ---
    start_aave_watchlist_updater(
        w_lists.aave_watchlist.clone(),
        Arc::new(contracts.aave.clone()),
        aave_config,
        shutdown_rx.clone(),
        aave_rx,
    )
    .await?;

    start_morpho_watchlist_updater(
        w_lists.morpho_watchlist.clone(),
        Arc::new(contracts.morpho.clone()),
        morpho_config,
        shutdown_rx.clone(),
        morpho_rx,
    )
    .await?;

    start_watchlist_pruner(
        aave_tx,
        morpho_tx,
        block_rx.resubscribe(),
        shutdown_rx.clone(),
    )
    .await?;

    start_profit_distributor(
        http_client.clone(),
        flash_liq_contract.clone(),
        history_repository.clone(),
        shutdown_rx.clone(),
    )
    .await?;

    start_liq_data_extractor(
        flash_liq_contract.clone(),
        history_repository.clone(),
        shutdown_rx.clone(),
        http_client.clone(),
    )
    .await?;

    start_block_sync_worker(
        alloy_provider.clone(),
        block_rx.resubscribe(),
        simulator.clone()
    )
    .await?;

    // Start BlockWatcher LAST after all background tasks are listening to `block_rx`
    start_block_watcher(
        ws_client.clone(),
        block_tx,
        shutdown_rx.clone()
    )
    .await?;

    tracing::info!("🚀 Liquidation engine started successfully");

    // Lifecycle Management
    tokio::signal::ctrl_c().await?;
    tracing::info!("🛑 Shutdown signal received");

    let _ = shutdown_tx.send(true);
    shutdown_all_tasks().await;
    tracing::info!("👋 Shutdown complete");

    Ok(())
}