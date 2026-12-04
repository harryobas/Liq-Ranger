use alloy::{
    network::Network,
    primitives::{hex, Address, Bytes},
    providers::Provider,
    sol_types::RevertReason,
};
use revm::{
    context_interface::result::{ExecutionResult, Output, ResultAndState},
    database::{AlloyDB, WrapDatabaseAsync},
    primitives::{map::FbBuildHasher, HashMap},
    state::Account,
    Context, DatabaseRef, ExecuteEvm, MainBuilder, MainContext,
};

use std::sync::Arc;
use errors::*;

use super::snapshot::{BlockSnapshot, SimulationTx};

#[derive(Debug, Clone)]
pub struct SimulationResult {
    pub success: bool,
    pub gas_used: u64,
    pub output: Bytes,
    pub revert_reason: Option<String>,
    pub state_diff: HashMap<Address, Account, FbBuildHasher<20>>,
}

impl SimulationResult {
    pub fn succeeded(&self) -> bool {
        self.success
    }

    pub fn failed(&self) -> bool {
        !self.success
    }
}
#[derive(Debug, Clone)]
pub struct SimulationEngine {
    chain_id: u64,
}

impl SimulationEngine {
    pub fn new(chain_id: u64) -> Self {
        Self { chain_id }
    }

    pub fn simulate<N, P>(
        &self,
        snapshot: Arc<BlockSnapshot<N, P>>,
        tx: SimulationTx,
    ) -> Result<SimulationResult>
    where
        P: Provider<N> + Clone + Unpin + 'static,
        N: Network + 'static,
        WrapDatabaseAsync<AlloyDB<N, P>>: DatabaseRef,
    {

        if !self.chain_id.eq(&tx.chain_id) {
            return Err(anyhow!(
                "Chain ID mismatch: SimulationEngine is configured for chain ID {}, but transaction is for chain ID {}",
                self.chain_id,
                tx.chain_id
            ));
        }

        // 1. Pass a mutable reference or clone of the database to avoid moving out of snapshot
        let mut db = snapshot.db.lock().map_err(|e| anyhow!("Failed to lock CacheDB: {}", e))?;

       // 2. Initialize Context with local CacheDB
        let mut ctx = Context::mainnet().with_db(&mut *db);

        // 3. Assign environment variables
        ctx.cfg.chain_id = self.chain_id;
        ctx.block = snapshot.block_env();

        // 4. Build mainnet EVM instance
        let mut evm = ctx.build_mainnet();

        // 5. Execute transaction using the ExecuteEvm trait
        let ResultAndState { result, state } = evm
            .transact(tx.into_revm())
            .map_err(|err| anyhow!("REVM execution error: {:?}", err))?;

        // 6. Parse result
        match result {
            ExecutionResult::Success { gas, output, .. } => {
                let output_bytes = match output {
                    Output::Call(b) => b,
                    Output::Create(b, _) => b,
                };

                Ok(SimulationResult {
                    success: true,
                    gas_used: gas.total_gas_spent(),
                    output: output_bytes,
                    revert_reason: None,
                    state_diff: state,
                })
            }

            ExecutionResult::Revert { gas, output, .. } => Ok(SimulationResult {
                success: false,
                gas_used: gas.total_gas_spent(),
                output: output.clone(),
                revert_reason: Some(decode_revert(&output)),
                state_diff: state,
            }),

            ExecutionResult::Halt { gas, reason, .. } => Ok(SimulationResult {
                success: false,
                gas_used: gas.total_gas_spent(),
                output: Bytes::new(),
                revert_reason: Some(format!("EVM halt: {:?}", reason)),
                state_diff: state,
            }),
        }
    }
}


fn decode_revert(output: &Bytes) -> String {
    if output.is_empty() {
        return "Execution reverted with empty reason".to_string();
    }

    // 1. RevertReason implements Display, which formats standard Error(string) and Panic(uint256) automatically
    if let Some(reason) = RevertReason::decode(output) {
        let formatted = reason.to_string();
        if !formatted.is_empty() {
            return formatted;
        }
    }

    // 2. Fallback for custom errors (e.g., error InsufficientBalance())
    if output.len() >= 4 {
        let selector = hex::encode(&output[..4]);
        if output.len() > 4 {
            let data = hex::encode(&output[4..]);
            format!("CustomError(selector: 0x{selector}, data: 0x{data})")
        } else {
            format!("CustomError(selector: 0x{selector})")
        }
    } else {
        format!("Execution reverted: 0x{}", hex::encode(output))
    }
}