use std::sync::{Arc, Mutex};

use errors::*;

use alloy::{
    network::{BlockResponse, Network},
    primitives::{Address, B256, Bytes, U256},
    providers::Provider,
    rpc::types::{Block, BlockId},
};

use revm::{
    bytecode::Bytecode,
    context::{BlockEnv, TxEnv},
    database::{AlloyDB, CacheDB, WrapDatabaseAsync},
    primitives::{TxKind, KECCAK_EMPTY},
    state::AccountInfo
};

use futures_util::future;

/// A point-in-time view of chain state used by REVM.
#[derive(Debug)]
pub struct BlockSnapshot<N, P>
where
    P: Provider<N> + Clone,
    N: Network,
{
    pub block_number: u64,
    pub block_hash: B256,
    pub block: Block,
    pub db: Arc<Mutex<CacheDB<WrapDatabaseAsync<AlloyDB<N, P>>>>>,
}

impl<N, P> BlockSnapshot<N, P>
where
    P: Provider<N> + Clone + 'static,
    N: Network,
{
    pub fn block_env(&self) -> BlockEnv {
        build_block_env::<N>(&self.block)
    }

    /// Pre-warms target accounts into the local CacheDB to avoid mid-execution RPC latency.
    pub async fn prewarm_snapshot(
        &mut self,
        addresses: &[Address],
        provider: Arc<P>,
    ) -> Result<()> {
        let block_id = BlockId::number(self.block_number);

        let futs = addresses.iter().map(|&address| {

            let provider = provider.clone();
            async move {
                let (balance, nonce, code) = tokio::try_join!(
                    provider.get_balance(address).block_id(block_id),
                    provider.get_transaction_count(address).block_id(block_id),
                    provider.get_code_at(address).block_id(block_id),
                )?;
                Ok((address, balance, nonce, code))
            }
        });


    let results = future::try_join_all(futs).await?;
    let mut db = self.db.lock().map_err(|e| anyhow!("Failed to lock CacheDB: {}", e))?;

    for (address, balance, nonce, code) in results {
        let (code_hash, bytecode) = if code.is_empty() {
            (KECCAK_EMPTY, Bytecode::new())
        } else {
            let b = Bytecode::new_raw(code.into());
            (b.hash_slow(), b)
        };

        db.insert_account_info(
            address,
            AccountInfo {
                balance,
                nonce,
                code_hash,
                code: Some(bytecode),
                account_id: None,
            },
        );
    }

        Ok(())
    }
}

/// Creates a REVM state snapshot at a specific block.
pub async fn create_snapshot<P, N>(
    provider: P,
    block_number: u64,
) -> Result<BlockSnapshot<N, P>>
where
    P: Provider<N> + Clone + 'static,
    N: Network,
    Block: From<<N as Network>::BlockResponse>,
{
    let block_id = BlockId::number(block_number);

    let block: Block = provider
        .get_block(block_id)
        .await?
        .ok_or_else(|| anyhow!("Block {block_number} not found"))?
        .into();

    let block_hash = block.header().hash;

    // AlloyDB wraps the provider and queries state relative to the specified block_id
    let alloy_db = AlloyDB::new(provider.clone(), block_id);
    let wrapped_db = WrapDatabaseAsync::new(alloy_db)
        .ok_or_else(|| anyhow!("Failed to wrap AlloyDB"))?;
    let cache_db = CacheDB::new(wrapped_db);

    Ok(BlockSnapshot {
        block_number,
        block_hash,
        block,
        db: Arc::new(Mutex::new(cache_db)),
    })
}

/// Builds REVM's BlockEnv from an Alloy RPC block response.
pub fn build_block_env<N>(block: &Block) -> BlockEnv
where
    N: Network,
{
    let header = block.header();

    BlockEnv {
        number: U256::from(header.number),
        timestamp: U256::from(header.timestamp),
        gas_limit: header.gas_limit,
        basefee: header.base_fee_per_gas.unwrap_or_default(),
        prevrandao: Some(header.mix_hash),
        difficulty: U256::ZERO,
        ..Default::default()
    }
}

/// Transaction parameters supplied to the local simulator.
#[derive(Debug, Clone)]
pub struct SimulationTx {
    pub caller: Address,
    pub transact_to: Address,
    pub data: Bytes,
    pub value: U256,
    pub gas_limit: u64,
    pub gas_price: u128,
    pub priority_fee: Option<u128>,
    pub chain_id: u64,
}

impl SimulationTx {
    pub fn into_revm(self) -> TxEnv {
        TxEnv {
            caller: self.caller,
            data: self.data,
            value: self.value,
            gas_limit: self.gas_limit,
            gas_price: self.gas_price,
            gas_priority_fee: self.priority_fee,
            chain_id: Some(self.chain_id),
            kind: TxKind::Call(self.transact_to),
            ..Default::default()
        }
    }
}

impl<N, P> Clone for BlockSnapshot<N, P>
where
    P: alloy::providers::Provider<N> + Clone,
    N: alloy::network::Network,
{
    fn clone(&self) -> Self {
        Self {
            block_number: self.block_number,
            block_hash: self.block_hash,
            block: self.block.clone(),
            db: Arc::clone(&self.db),   // Arc clone, not CacheDB clone
        }
    }
}

