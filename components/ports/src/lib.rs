use async_trait::async_trait;
use ethers::types::{Address, H256, U256};
use errors::Result;
use domain::{
    BorrowerProfile,
    LiquidationJob,
    MarketQuote,
    DistributionRecord,
    LiquidationRecord,
    SimulationResult
};

#[async_trait]
pub trait LendingProtocolReader: Send + Sync {
    async fn fetch_liquidation_candidates(&self) -> Result<Vec<BorrowerProfile>>;
    fn name(&self) -> &'static str;
}

#[async_trait]
pub trait DexRouteFinder: Send + Sync {
    async fn get_swap_quote(
        &self,
        src_token: Address,
        dest_token: Address,
        src_decimals: u8,
        dest_decimals: u8,
        amount: U256,
    ) -> Result<MarketQuote>;
}

#[async_trait]
pub trait EvmSimulator: Send + Sync {
    async fn simulate_liquidation(
        &self,
        call_data: ethers::types::Bytes,
    ) -> Result<SimulationResult>;
}

#[async_trait]
pub trait LiquidationContract: Send + Sync {
    async fn execute_liquidation(
        &self,
        job: LiquidationJob,
        gas_limit: U256,
    ) -> Result<H256>;

    fn build_call_data(&self, job: LiquidationJob) -> Result<ethers::types::Bytes>;
}

#[async_trait::async_trait]
pub trait ProtocolWatchList: Sync + Send {
    async fn remove(&self, identity: &str) -> Result<()>;
    async fn add(&self, identity: &str) -> Result<()>;
    fn snapshot(&self) -> Vec<String>;
}

#[async_trait::async_trait]
pub trait Bootstrap: Send + Sync {
    async fn run(&self) -> Result<()>;
    fn name(&self) -> &'static str;
}

#[async_trait::async_trait]
pub trait HistoryRepository: Sync + Send {
    async fn save_liquidation(&self, record: LiquidationRecord) -> Result<()>;
    async fn save_distribution(&self, record: DistributionRecord) -> Result<()>;
    async fn active_assets(&self) -> Result<Vec<Address>>;

}
