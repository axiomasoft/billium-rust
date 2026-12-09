mod documents;
mod payment;
mod transport;

use std::{error::Error, sync::Arc, time::Duration};

use billium_api::HostSpi;
use billium_store_pg::{FinancialContext, PgStore};
use billium_wire::Ed25519Signer;
use serde::Deserialize;

use transport::Transport;

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SpiConfig {
    payment: Option<payment::PaymentConfig>,
    rendering: Option<documents::RenderConfig>,
}

impl SpiConfig {
    pub(crate) fn build(
        self,
        store: &PgStore,
        context: &FinancialContext,
        signer: Ed25519Signer,
    ) -> Result<HostSpi, Box<dyn Error>> {
        if self.payment.is_none() && self.rendering.is_none() {
            return Ok(HostSpi::default());
        }
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .connect_timeout(Duration::from_secs(1))
            .timeout(Duration::from_secs(2))
            .build()?;
        let transport = Arc::new(Transport { client, signer });
        Ok(HostSpi {
            execution: self
                .payment
                .map(|config| config.build(transport.clone(), store, context))
                .transpose()?,
            rendering: self
                .rendering
                .map(|config| config.build(transport, store))
                .transpose()?,
        })
    }
}
