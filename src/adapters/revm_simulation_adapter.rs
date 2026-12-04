use std::sync::Arc;
use ethers::signers::Signer;

use alloy::network::Network;
use alloy::providers::Provider;
use alloy::primitives::{U256, Bytes};
use revm::DatabaseRef;

use errors::*;
use ports::EvmSimulator;
use revm::primitives::Address;
use simulation::{
    BlockSnapshot,
    SimulationEngine,
    SimulationTx,
};

use arc_swap::ArcSwap;

use crate::{constants, core::types::SimulationResult};

pub struct RevmSimulator<N, P>
where
    P: Provider<N> + Clone + 'static,
    N: Network + 'static,
{
    snapshot: ArcSwap<BlockSnapshot<N, P>>,
    engine: SimulationEngine,
}

impl<N, P> RevmSimulator<N, P>
where
    P: Provider<N> + Clone + 'static,
    N: Network + 'static,
{
    pub fn new(initial_snapshot: BlockSnapshot<N, P>, chain_id: u64) -> Self {
        Self {
            snapshot: ArcSwap::from_pointee(initial_snapshot),
            engine: SimulationEngine::new(chain_id),
        }
    }

    /// Exposes a getter for the underlying snapshot.
    pub fn update_snapshot(&self, new_snapshot: BlockSnapshot<N, P>) {
        self.snapshot.store(Arc::new(new_snapshot));
    }
}

#[async_trait::async_trait]
impl<N, P> EvmSimulator for RevmSimulator<N, P>
where
    P: Provider<N> + Clone + Unpin + Send + Sync + 'static,
    N: Network + Send + Sync + 'static,
    revm::database::WrapDatabaseAsync<revm::database::AlloyDB<N, P>>: DatabaseRef,
{
    async fn simulate_liquidation(&self, call_data: ethers::types::Bytes) -> Result<SimulationResult> {
        let call_data = Bytes::from(call_data.to_vec());
        let tx = SimulationTx{
            caller: Address::from_slice(constants::WALLET.address().as_bytes()),
            transact_to: Address::from_slice(constants::FLASH_LIQUIDATOR.as_bytes()),
            data: call_data,
            value: U256::ZERO,
            gas_limit: 2_000_000,
            gas_price: 50_000_000_000,
            priority_fee: None,
            chain_id: constants::CHAIN_ID,

        };
        // Load an atomic snapshot guard (zero-lock read)
        let snapshot_guard = self.snapshot.load();

        // snapshot_guard derefs to Arc<BlockSnapshot>
        let snapshot = (*snapshot_guard).clone();

        let engine = self.engine.clone();

        // Offload synchronous REVM execution and adapter block_in_place calls to blocking pool
        let result = tokio::task::spawn_blocking(move || engine.simulate(snapshot, tx))
            .await
            .map_err(|e| anyhow!("Simulation task join error: {e}"))??;

        let sim_result = SimulationResult{
            success: result.success,
            gas_used: result.gas_used,
            revert_reason: result.revert_reason
        };

        Ok(sim_result)
    }
}