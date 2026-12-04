use std::str::FromStr;
use async_trait::async_trait;
use domain::{DistributionRecord, LiquidationRecord};
use ports::HistoryRepository;
use sqlx::{SqlitePool, Row};

use errors::*;

pub struct SqliteHistoryAdapter {
    pool: SqlitePool,
}

impl SqliteHistoryAdapter {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl HistoryRepository for SqliteHistoryAdapter {
    async fn save_liquidation(&self, record: LiquidationRecord) -> Result<()> {
        sqlx::query(
            r#"
            INSERT OR IGNORE INTO liquidations (
                tx_hash, protocol, borrower, profit_asset, profit_symbol,
                collateral_asset, collateral_symbol, profit_amount, block_number, timestamp
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
            "#,
        )
        .bind(&record.tx_hash)
        .bind(&record.protocol)
        .bind(record.borrower.to_string())
        .bind(record.profit_asset.to_string())
        .bind(&record.profit_symbol)
        .bind(record.collateral_asset.to_string())
        .bind(&record.collateral_symbol)
        .bind(record.profit_amount)
        .bind(record.block_number)
        .bind(record.timestamp)
        .execute(&self.pool)
        .await?;

        Ok(())
    }

    async fn save_distribution(&self, record: DistributionRecord) -> Result<()> {
        sqlx::query(
            r#"
            INSERT OR IGNORE INTO distributions (
                tx_hash, asset, asset_symbol, amount, owner_share, breet_share, timestamp
            ) VALUES (?, ?, ?, ?, ?, ?, ?)
            "#,
        )
        .bind(&record.tx_hash)
        .bind(&record.asset)
        .bind(&record.asset_symbol)
        .bind(record.amount)
        .bind(record.owner_share)
        .bind(record.breet_share)
        .bind(record.timestamp)
        .execute(&self.pool)
        .await?;

        Ok(())
    }

    async fn active_assets(&self) -> Result<Vec<ethers::types::Address>> {
        let sql = r#"
        SELECT profit_asset AS asset_addr FROM liquidations
        UNION
        SELECT collateral_asset AS asset_addr FROM liquidations"#;

        let rows = sqlx::query(sql).fetch_all(&self.pool).await?;

        let mut assets = Vec::new();
        for row in rows {
            if let std::result::Result::Ok(addr_str) = row.try_get::<String, _>("asset_addr") {
            if let std::result::Result::Ok(addr) = ethers::types::Address::from_str(&addr_str) {
                    assets.push(addr);
                }
            }
        }
        Ok(assets)
    }
}


