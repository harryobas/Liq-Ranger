pub mod abi_bindings;
pub mod task_manager;

use std::sync::Arc;
use errors::Result;
use ethers::{
    providers::{Middleware, PubsubClient},

};
use sled::Db;
use tokio::sync::{
    broadcast::{Receiver, Sender},
    mpsc, watch,
};

use crate::{
    adapters::sqlite_history_adapter::SqliteHistoryAdapter,
    block_watcher::{BlockWatcher, run_block_sync_worker},
    common::abi_bindings::{
            AaveOracle,
            IAaveV3Pool,
            IFlashLiquidator,
            IMorphoBlue,
            IMulticall3,
            IQuoterV2,
            ISwapRouter,
            UiPoolDataProvider
        }, config, constants,
    };

    use crate::core::{
        types::{LiqPayload, AdminCmd},
        services::{
            liquidation_engine::PipelineEngine,
            protocol_scanner::ProtocolScanner,
            liq_data_extractor::LiqDataExtractor,
            profit_distributor::ProfitDistributor,
            watchlist_pruner::WatchListPruner,
        }
    };
    use crate::{
        adapters::revm_simulation_adapter::RevmSimulator,
        watchlists::{
            aave_watchlist::AaveWatchList,
            bootstrap_state::BootstrapState,
            morpho_watchlist::MorphoWatchList,
            watchlist_updaters::{
                aave_watchlist_updater::AaveWatchListUpdater,
                morpho_watchlist_updater::MorphoWatchListUpdater,
            }
        },
    };

    use ports::LendingProtocolReader;

     use alloy::{
        network::Network,
        providers::Provider,
        rpc::types::Block,
    };


#[derive(Debug, Clone)]
pub struct CoreContracts<M> {
    pub aave: IAaveV3Pool<M>,
    pub aave_oracle: AaveOracle<M>,
    pub ui_pool_data_provider: UiPoolDataProvider<M>,
    pub morpho: IMorphoBlue<M>,
    pub flash_liq: IFlashLiquidator<M>,
    pub quoter: IQuoterV2<M>,
    pub swaper: ISwapRouter<M>,
    pub multi_call: IMulticall3<M>
}

pub struct WatchLists {
    pub aave_watchlist: Arc<AaveWatchList>,
    pub morpho_watchlist: Arc<MorphoWatchList>,
    pub bootstrap_state: Arc<BootstrapState>,
}


pub fn fetch_contracts<M: Middleware + 'static>(
    client: Arc<M>,
) -> errors::Result<CoreContracts<M>> {
    let liq_addr = *constants::FLASH_LIQUIDATOR;
    let aave_addr = *constants::AAVE_V3_POOL;
    let morpho_addr = *constants::MORPHO_BLUE;
    let oracle_addr = *constants::AAVE_ORACLE;
    let ui_pool_data_addr = *constants::UIPOOL_DATA_PROVIDER;
    let quoter_addr = *constants::UNISWAPV3_QUOTER_V2;
    let swaper_addr = *constants::UNISWAPV3_ROUTER_02;
    let multi_call_addr = *constants::MULTICALL3_ADDRESS;

    let flash_liq = IFlashLiquidator::new(liq_addr, client.clone());
    let aave = IAaveV3Pool::new(aave_addr, client.clone());
    let morpho = IMorphoBlue::new(morpho_addr, client.clone());
    let aave_oracle = AaveOracle::new(oracle_addr, client.clone());
    let ui_pool_data_provider = UiPoolDataProvider::new(ui_pool_data_addr, client.clone());
    let quoter = IQuoterV2::new(quoter_addr, client.clone());
    let swaper = ISwapRouter::new(swaper_addr, client.clone());
    let multi_call = IMulticall3::new(multi_call_addr, client.clone());

    Ok(CoreContracts {
        aave,
        morpho,
        flash_liq,
        aave_oracle,
        ui_pool_data_provider,
        quoter,
        swaper,
        multi_call

    })
}

pub fn fetch_watchlists(db: Arc<Db>) -> errors::Result<WatchLists> {
    Ok(WatchLists {
        aave_watchlist: Arc::new(AaveWatchList::new(db.clone())?),
        morpho_watchlist: Arc::new(MorphoWatchList::new(db.clone())?),
        bootstrap_state: Arc::new(BootstrapState::new(db)?),
    })
}


pub async fn start_aave_watchlist_updater<M: Middleware + 'static>(
    watch_list: Arc<AaveWatchList>,
    pool: Arc<IAaveV3Pool<M>>,
    config: Arc<config::AaveConfig>,
    shutdown: watch::Receiver<bool>,
    cmd_rx: mpsc::Receiver<AdminCmd>,
) -> Result<()> {
    let mut aave_updater = AaveWatchListUpdater::new(watch_list, pool, config, shutdown, cmd_rx);
    task_manager::spawn_named_and_register("aave_watchlist_updater", async move {
        if let Err(e) = aave_updater.start().await {
            tracing::error!("❌ Aave watchlist updater failed: {:?}", e);
        }
    })
    .await;

    Ok(())
}

pub async fn start_morpho_watchlist_updater<M: Middleware + 'static>(
    list: Arc<MorphoWatchList>,
    morpho: Arc<IMorphoBlue<M>>,
    config: Arc<config::MorphoConfig>,
    shutdown: watch::Receiver<bool>,
    cmd_rx: mpsc::Receiver<AdminCmd>,
) -> Result<()> {
    let morpho_updater = MorphoWatchListUpdater::new(list, morpho, config, shutdown, cmd_rx);
    task_manager::spawn_named_and_register("morpho_watchlist_updater", async move {
        if let Err(e) = morpho_updater.start().await {
            tracing::error!("❌ Morpho watchlist updater failed: {:?}", e);
        }
    })
    .await;

    Ok(())
}

pub async fn start_block_watcher<M>(
    client: Arc<M>,
    tx: Sender<u64>,
    shutdown: watch::Receiver<bool>,
) -> Result<()>
where
    M: Middleware + 'static,
    <M as Middleware>::Provider: PubsubClient,
{
    let block_watcher = BlockWatcher::new(client, tx, shutdown);

    task_manager::spawn_named_and_register("block_watcher", async move {
        if let Err(e) = block_watcher.start().await {
            tracing::error!("❌ Block watcher task failed: {:?}", e);
        }
    })
    .await;

    Ok(())
}

pub async fn start_protocol_scanner<M: Middleware + 'static>(
    readers: Vec<Arc<dyn LendingProtocolReader + Send + Sync>>,
    payload_tx: mpsc::Sender<LiqPayload>,
    client: Arc<M>,
    receiver: Receiver<u64>,
    shutdown: watch::Receiver<bool>,
) -> Result<()> {
    let mut scanner = ProtocolScanner::new(
        readers,
        payload_tx,
        client,
        receiver,
        shutdown,
    );

    task_manager::spawn_named_and_register("protocol_scanner", async move {
        if let Err(e) = scanner.start().await {
            tracing::error!("❌ Protocol scanner task failed: {:?}", e);
        }
    })
    .await;

    Ok(())
}

pub async fn start_pipeline_engine<M: Middleware + 'static>(
    pipeline_engine: Arc<PipelineEngine<M>>,
    payload_rx: mpsc::Receiver<LiqPayload>,
    shutdown_rx: watch::Receiver<bool>,
    concurrency_limit: usize,
) -> Result<()> {
    task_manager::spawn_named_and_register("pipeline_engine", async move {
        pipeline_engine.start_pipeline(payload_rx, shutdown_rx, concurrency_limit);
    })
    .await;

    Ok(())
}

pub async fn start_watchlist_pruner(
    aave_cmd: mpsc::Sender<AdminCmd>,
    morpho_cmd: mpsc::Sender<AdminCmd>,
    block_rx: Receiver<u64>,
    shutdown: watch::Receiver<bool>,
) -> Result<()> {
    let mut pruner = WatchListPruner::new(aave_cmd, morpho_cmd, block_rx, shutdown);
    task_manager::spawn_named_and_register("watchlist_pruner", async move {
        if let Err(e) = pruner.start().await {
            tracing::error!("❌ Watcher list pruner task failed: {:?}", e);
        }
    })
    .await;

    Ok(())
}

pub async fn start_profit_distributor<M: Middleware + 'static>(
    client: Arc<M>,
    contract: Arc<IFlashLiquidator<M>>,
    history_repo: Arc<SqliteHistoryAdapter>,
    shutdown: watch::Receiver<bool>,
) -> Result<()> {
    let distributor = Arc::new(ProfitDistributor::new(
        client,
        contract, history_repo
    ));

    task_manager::spawn_named_and_register("profit_distributor", async move {
        if let Err(e) = distributor.start(shutdown).await {
            tracing::error!("❌ ProfitDistributor task error: {:?}", e);
        }
    })
    .await;

    Ok(())
}

pub async fn start_liq_data_extractor<M: Middleware + 'static>(
    flash_liquidator: Arc<IFlashLiquidator<M>>,
    history_repo: Arc<SqliteHistoryAdapter>,
    shutdown: watch::Receiver<bool>,
    provider: Arc<M>,
) -> Result<()> {
    let data_extractor = LiqDataExtractor::new(
        flash_liquidator,
        history_repo,
        shutdown,
        provider
    );
    task_manager::spawn_named_and_register("liq_data_extractor", async move {
        if let Err(e) = data_extractor.start().await {
            tracing::error!("❌ Liq data extractor task failed: {:?}", e);
        }
    })
    .await;

    Ok(())
}

pub async fn start_block_sync_worker<P, N>(
    provider: Arc<P>,
    block_rx: Receiver<u64>,
    simulator: Arc<RevmSimulator<N, P>>,
) -> Result<()>
where
    P: Provider<N> + Clone + 'static,
    N: Network<BlockResponse = Block> + 'static,
{
    task_manager::spawn_named_and_register("block_sync_worker", async move {
        run_block_sync_worker(provider, block_rx, simulator).await;
    })
    .await;

    Ok(())
}

