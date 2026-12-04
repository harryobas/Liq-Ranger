use std::sync::Arc;
use crate::{
    constants::PREWARM_ADDRESSES,
    adapters::revm_simulation_adapter::RevmSimulator
};

use ethers::providers::{Middleware, PubsubClient};
use futures_util::StreamExt;
use tokio::sync::{broadcast::{Sender, Receiver}, watch};

 use alloy::{
        network::Network,
        providers::Provider,
        rpc::types::Block,
    };
use simulation::create_snapshot;

#[derive(Clone)]
pub struct BlockWatcher<M> {
    client: Arc<M>,
    tx: Sender<u64>,
    shutdown: watch::Receiver<bool>,
}

impl<M> BlockWatcher<M>
where
    M: Middleware + 'static,
    <M as Middleware>::Provider: PubsubClient,
{
    pub fn new(client: Arc<M>, tx: Sender<u64>, shutdown: watch::Receiver<bool>) -> Self {
        Self {
            client,
            tx,
            shutdown,
        }
    }

    pub async fn start(mut self) -> errors::Result<()> {
        // 1. Log immediately so we know the task is alive
        tracing::info!("⛓️ Block watcher task initialized");

        loop {
            // 2. Check for shutdown before trying to reconnect
            if *self.shutdown.borrow() {
                break;
            }

            tracing::info!("📡 Attempting to subscribe to blocks...");

            // 3. Attempt subscription with a timeout or error handling
            let mut stream = match self.client.subscribe_blocks().await {
                Ok(s) => {
                    tracing::info!("✅ Block subscription active");
                    s
                }
                Err(e) => {
                    tracing::error!("❌ Failed to subscribe to blocks: {}. Retrying in 5s...", e);
                    tokio::time::sleep(tokio::time::Duration::from_secs(5)).await;
                    continue;
                }
            };

            // 4. Inner loop for processing blocks
            loop {
                tokio::select! {
                    _ = self.shutdown.changed() => {
                        tracing::info!("🛑 Block watcher shutting down");
                        return Ok(());
                    }

                    maybe_block = stream.next() => {
                        match maybe_block {
                            Some(block) => {
                                if let Some(number) = block.number {
                                    let block_number = number.as_u64();
                                    let _ = self.tx.send(block_number);
                                    tracing::debug!("🧱 New block {}", block_number);
                                }
                            }
                            None => {
                                tracing::warn!("⚠️ Block stream ended. Reconnecting...");
                                break; // Exit inner loop to re-subscribe
                            }
                        }
                    }
                }
            }
        }

        Ok(())
    }
}

pub async fn run_block_sync_worker<P, N>(
    provider: Arc<P>,
    mut block_rx: Receiver<u64>,
    simulator: Arc<RevmSimulator<N, P>>,
) where
    P: Provider<N> + Clone + 'static,
    N: Network<BlockResponse = Block> + 'static,
{

    while let Ok(block_number) = block_rx.recv().await {
        tracing::info!(target: "block_sync", "🔄 New block detected ({block_number}). Updating REVM snapshot...");

        // 1. Create a fresh state snapshot for the new block
        match create_snapshot((*provider).clone(), block_number).await {
            Ok(mut snapshot) => {
                // 2. Pre-warm target accounts concurrently
                if let Err(e) = snapshot.prewarm_snapshot(&PREWARM_ADDRESSES, provider.clone()).await {
                    tracing::error!(target: "block_sync", "❌ Failed to pre-warm snapshot for block {block_number}: {e}");
                    continue;
                }

                // 3. Atomically store/swap the snapshot in the RevmSimulator (via ArcSwap)
                simulator.update_snapshot(snapshot);
                tracing::info!(target: "block_sync", "✨ REVM snapshot successfully updated for block {block_number}");
            }
            Err(e) => {
                tracing::error!(target: "block_sync", "❌ Failed to create snapshot for block {block_number}: {e}");
            }
        }
    }
}





