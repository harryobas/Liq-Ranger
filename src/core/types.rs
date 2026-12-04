use ethers::types::{Address, H256, U256};
use std::sync::Arc;

use crate::helpers::morpho_math_helpers::to_assets_up;
pub use crate::common::abi_bindings::LiquidationParams;
use crate::constants::{ORACLE_PRICE_SCALE, WAD};

pub use domain::*;


pub trait HealthCheck {
    fn is_healthy(&self, market: &Market, lltv: &U256, price: &U256) -> bool;
}


#[derive(Clone)]
pub struct LiqPayload {
    pub profile: BorrowerProfile,
    pub reader: Arc<dyn ports::LendingProtocolReader + Send + Sync>,
    pub block_number: u64,
}

pub enum AdminCmd {
    Prune,
    StatusCheck,
}

impl HealthCheck for Position {
    fn is_healthy(&self, market: &Market, lltv: &U256, price: &U256) -> bool {
        let collateral_value = U256::from(self.collateral) * *price / *ORACLE_PRICE_SCALE;
        let max_borrow = collateral_value * *lltv / *WAD;

        let borrowed_assets = to_assets_up(
            U256::from(self.borrow_shares),
            U256::from(market.total_borrow_assets),
            U256::from(market.total_borrow_shares),
        );

        max_borrow >= borrowed_assets
    }
}

impl From<LiquidationJob> for LiquidationParams {
    fn from(value: LiquidationJob) -> Self {
        let market_id = {
            if let Some(id) = value.market_id {
                id.to_fixed_bytes()
            } else {
                H256::zero().to_fixed_bytes()
            }
        };

        let repaid_shares = value.repaid_shares.unwrap_or_else(U256::zero);
        let seized_assets = value.seized_assets.unwrap_or_else(U256::zero);

        match value.protocol {
            Protocol::Aave => Self {
                mode: 0,
                borrower: value.borrower,
                aave_debt_asset: value.debt_asset,
                aave_collateral: value.collateral_asset,
                aave_debt_to_cover: value.debt_to_cover,
                morpho_market_id: market_id,
                morpho_repaid_shares: repaid_shares,
                morpho_seized_assets: seized_assets,
                compound_collateral: Address::zero(),
                compound_debt_asset: Address::zero(),
                compound_debt_to_cover: U256::zero(),
                compound_min_collateral: U256::zero(),
                swap_target: value.swap_target,
                swap_allowance_target: value.swap_proxy,
                swap_data: value.swap_data,
                flash_asset: value.debt_asset,
                min_amt_out: value.min_amt_out,
            },
            Protocol::Morpho => Self {
                mode: 1,
                borrower: value.borrower,
                aave_debt_asset: Address::zero(),
                aave_collateral: Address::zero(),
                aave_debt_to_cover: U256::zero(),
                morpho_market_id: market_id,
                morpho_repaid_shares: repaid_shares,
                morpho_seized_assets: seized_assets,
                compound_collateral: Address::zero(),
                compound_debt_asset: Address::zero(),
                compound_debt_to_cover: U256::zero(),
                compound_min_collateral: U256::zero(),
                swap_target: value.swap_target,
                swap_allowance_target: value.swap_proxy,
                swap_data: value.swap_data,
                flash_asset: value.debt_asset,
                min_amt_out: value.min_amt_out,
            },
        }
    }
}
