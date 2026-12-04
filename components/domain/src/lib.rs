
use errors::{Result, Error, anyhow};
use ethers::types::{Address, H256, U256, Bytes};
use serde::Serialize;
use std::str::FromStr;


#[derive(Debug, Clone, Serialize)]
pub struct BorrowerProfile {
    pub address: Address,
    pub repaid_shares: Option<U256>,
    pub seized_assets: Option<U256>,
    pub market_id: Option<H256>,
    pub debt_asset: Address,
    pub debt_to_cover: U256,
    pub collateral_asset: Address,
    pub seize_amount: U256,
    pub src_decimals: u8,
    pub dest_decimals: u8,
    pub protocol: Protocol,
    pub identity: String,
}

#[derive(Debug, Clone)]
pub struct MarketQuote {
    pub swap_target: Address,
    pub token_transfer_proxy: Address,
    pub swap_data: Bytes,
    pub min_amt_out: U256,
}

#[derive(Debug, Clone)]
pub struct LiquidationJob {
    pub borrower: Address,
    pub debt_asset: Address,
    pub collateral_asset: Address,
    pub debt_to_cover: U256,
    pub swap_target: Address,
    pub swap_proxy: Address,
    pub swap_data: Bytes,
    pub repaid_shares: Option<U256>,
    pub seized_assets: Option<U256>,
    pub market_id: Option<H256>,
    pub protocol: Protocol,
    pub min_amt_out: U256,
    pub identity: String,
    pub seize_amount: U256,
}

pub struct TxPayload {
    pub job: LiquidationJob,
    pub gas_used: u64,
}

pub struct SimulationResult {
    pub success: bool,
    pub gas_used: u64,
    pub revert_reason: Option<String>,
}

#[derive(Debug)]
pub enum LiquidationMode {
    RepayShares {
        repaid_shares: U256,
        expected_seized_assets: U256,
    },
    SeizeCollateral {
        seized_assets: U256,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TrackerIdentity {
    AaveV3 { borrower: Address, reserve: Address },
    MorphoBlue { market_id: H256, borrower: Address },
    Compound3 { borrower: Address },
}

impl TrackerIdentity {
    pub fn to_string_id(&self) -> String {
        // Fix: Use lower-case explicit hex serialization {:#x} to decouple from debug formatting updates
        match self {
            Self::AaveV3 { borrower, reserve } => {
                format!("aave:{:#x}:{:#x}", borrower, reserve)
            }
            Self::MorphoBlue {
                market_id,
                borrower,
            } => {
                format!("morpho:{:#x}:{:#x}", market_id, borrower)
            }
            Self::Compound3 { borrower } => {
                format!("comet:{:#x}", borrower)
            }
        }
    }
}

impl FromStr for TrackerIdentity {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let parts: Vec<&str> = s.split(':').collect();
        if parts.is_empty() {
            return Err(anyhow!("Empty identity string"));
        }

        match parts[0] {
            "aave" => {
                if parts.len() != 3 {
                    return Err(anyhow!("Invalid Aave string layout"));
                }
                Ok(Self::AaveV3 {
                    borrower: Address::from_str(parts[1])?,
                    reserve: Address::from_str(parts[2])?,
                })
            }
            "morpho" => {
                if parts.len() != 3 {
                    return Err(anyhow!("Invalid Morpho string layout"));
                }
                Ok(Self::MorphoBlue {
                    market_id: H256::from_str(parts[1])?,
                    borrower: Address::from_str(parts[2])?,
                })
            }
            "comet" => {
                if parts.len() != 2 {
                    return Err(anyhow!("Invalid Compound string layout"));
                }
                Ok(Self::Compound3 {
                    borrower: Address::from_str(parts[1])?,
                })
            }
            _ => Err(anyhow!(
                "Unknown protocol prefix signature: {}",
                parts[0]
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Protocol {
    Morpho,
    Aave,
}

pub struct Market {
    pub total_borrow_assets: u128,
    pub total_borrow_shares: u128,
}

pub struct Position {
    pub borrow_shares: u128,
    pub collateral: u128,
}

#[derive(Debug, Clone)]
pub struct LiquidationRecord {
    pub timestamp: i64,
    pub block_number: i64,
    pub protocol: String,
    pub borrower: Address,
    pub collateral_asset: Address,
    pub profit_asset: Address,
    pub profit_amount: f64,
    pub profit_symbol: String,
    pub collateral_symbol: String,
    pub tx_hash: String,
}

#[derive(Debug, Clone)]
pub struct DistributionRecord {
    pub tx_hash: String,
    pub asset: String,
    pub asset_symbol: String,
    pub amount: f64,
    pub owner_share: f64,
    pub breet_share: f64,
    pub timestamp: i64,
}