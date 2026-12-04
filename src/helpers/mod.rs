pub mod aave_math_helpers;
pub mod morpho_math_helpers;


use std::sync::Arc;

use errors::*;

use ethers::{
    providers::Middleware,
    types::{Address, H256, U256},
    utils::format_units,
};

use crate::{
    common::abi_bindings::{IERC20, IAaveV3Pool, IMorphoBlue},
    constants::{TOKEN_DECIMAL_CACHE, TOKEN_SYMBOL_CACHE, ATOKENS_ADDR},
    config::AaveConfig,
};


pub async fn get_token_decimals<M: Middleware + 'static>(
    token: Address,
    provider: Arc<M>,
) -> Result<u8> {
    if let Some(dec) = TOKEN_DECIMAL_CACHE.get(&token) {
        return Ok(*dec.value());
    }

    let contract = IERC20::new(token, provider);
    let result = contract.decimals().call().await?;

    TOKEN_DECIMAL_CACHE.insert(token, result);
    Ok(result)
}

pub async fn get_token_symbol<M: Middleware + 'static>(
    token: Address,
    provider: Arc<M>,
) -> Result<String> {
    if let Some(symbol) = TOKEN_SYMBOL_CACHE.get(&token) {
        return Ok(symbol.value().clone());
    }

    let contract = IERC20::new(token, provider);
    let result = contract.symbol().call().await?;

    TOKEN_SYMBOL_CACHE.insert(token, result.clone());
    Ok(result)
}

async fn resolve_atoken<M: Middleware + 'static>(
    pool: &IAaveV3Pool<M>,
    asset: Address,
) -> Result<Address> {
    if let Some(addr) = ATOKENS_ADDR.get(&asset) {
        return Ok(*addr);
    }

    let data = pool.get_reserve_data(asset).call().await?;
    ATOKENS_ADDR.insert(asset, data.a_token_address);
    Ok(data.a_token_address)
}

pub async fn has_outstanding_debt<M: Middleware + 'static>(
    borrower: Address,
    reserve: Address,
    pool: &IAaveV3Pool<M>,
    config: &AaveConfig,
) -> Result<bool> {
    let vdebt = config
        .vdebt_tokens
        .get(&reserve)
        .ok_or_else(|| anyhow!("missing vDebt token for reserve {:?}", reserve))?;

    let token = IERC20::new(*vdebt, pool.client());
    let debt = token.balance_of(borrower).call().await?;

    Ok(!debt.is_zero())
}

pub async fn has_outstanding_debt_morpho<M: Middleware + 'static>(
    morpho: Arc<IMorphoBlue<M>>,
    borrower: Address,
    market: H256,
) -> Result<bool> {
    let market_bytes = market.to_fixed_bytes();
    let (_supply_shares, borrow_shares, _collateral) =
        morpho.position(market_bytes, borrower).call().await?;

    Ok(borrow_shares != 0)
}

pub fn format_token_amount(amount: U256, decimals: u8, symbol: &str) -> String {
    if amount.is_zero() {
        return format!("0 {}", symbol);
    }

    match format_units(amount, decimals as u32) {
        std::result::Result::Ok(formatted) => {
            // Trim to max 4 decimal places for clean log scannability
            let formatted_str = if let Some((integer, fractional)) = formatted.split_once('.') {
                let truncated = &fractional[..fractional.len().min(4)];
                let trimmed = truncated.trim_end_matches('0');
                if trimmed.is_empty() {
                    integer.to_string()
                } else {
                    format!("{}.{}", integer, trimmed)
                }
            } else {
                formatted
            };

            format!("{} {}", formatted_str, symbol)
        }
        Err(_) => format!("{} {}", amount, symbol),
    }
}

pub fn unravel_errors(message: &str, error: &Error) {
    if !message.is_empty() {
        tracing::error!("{message}");
    }
    tracing::error!("{error}");
    let mut cause = error.source();
    while let Some(e) = cause {
        tracing::error!("Reason: {e}");
        cause = e.source();
    }
}
