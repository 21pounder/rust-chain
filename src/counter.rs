use alloy::{
    contract,
    primitives::{Address, U256},
    providers::{Provider, RootProvider},
    sol,
    transports::TransportError,
};

sol!(
    #[sol(rpc)]
    CounterContract,
    "src/counter.json"
);

#[derive(Debug, Clone)]
pub struct Counter {
    pub client: RootProvider,
    pub contract: CounterContract::CounterContractInstance<RootProvider>,
}

impl Counter {
    pub fn new(provider: RootProvider, address: Address) -> Self {
        let contract = CounterContract::new(address, provider.clone());
        Self {
            client: provider,
            contract,
        }
    }
    pub async fn get_number(&self) -> Result<U256, contract::Error> {
        self.contract.number().call().await
    }

    pub async fn get_block_number(&self) -> Result<u64, TransportError> {
        self.client.get_block_number().await
    }
}
