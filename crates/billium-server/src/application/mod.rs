use billium_api::{HostOperations, HttpProfile};
use billium_platform::ModuleManifest;
use serde::Serialize;

#[derive(Clone, Serialize)]
pub(crate) struct Composition {
    pub profile: &'static str,
    pub modules: Vec<&'static str>,
    pub accounting_export: bool,
    pub history_import: bool,
    pub accounting_wakeup: bool,
    pub otlp_metrics: bool,
    pub outgoing_payments: bool,
}

impl Composition {
    pub(crate) fn from_config(
        config: &crate::HostConfig,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let profile = match config.profile {
            HttpProfile::LedgerOnly => "ledger-only",
            HttpProfile::EmbeddedCommerz => "embedded-commerz",
            HttpProfile::RemoteBillium if cfg!(feature = "remote") => "remote-billium",
            _ => return Err("billium.server.composition_unavailable".into()),
        };
        let accounting_wakeup = config
            .accounting_subscriber
            .as_ref()
            .is_some_and(|settings| settings.wakeup_url.is_some());
        if (accounting_wakeup || config.otlp_metrics.is_some()) && !cfg!(feature = "remote") {
            return Err("optional workers require a build with --features remote".into());
        }
        if config
            .accounting_subscriber
            .as_ref()
            .is_some_and(|settings| {
                settings.wakeup_ca_pem.is_some() && settings.wakeup_url.is_none()
            })
        {
            return Err("wakeup_ca_pem requires wakeup_url".into());
        }
        if config.otlp_metrics.as_ref().is_some_and(|settings| {
            settings.endpoint.is_empty()
                || settings
                    .ca_pem
                    .as_ref()
                    .is_some_and(|path| path.as_os_str().is_empty())
        }) {
            return Err("invalid otlp_metrics endpoint or CA path".into());
        }
        if config.otlp_metrics.is_some() && config.profile != HttpProfile::RemoteBillium {
            return Err("otlp_metrics requires the remote-billium profile".into());
        }
        if config.outgoing_payments {
            return Err("billium.server.execution_ports_unavailable".into());
        }
        let modules = Self::modules(config.host_operations)?;
        Ok(Self {
            profile,
            modules,
            accounting_export: config.accounting_subscriber.is_some(),
            history_import: config.history_import.is_some(),
            accounting_wakeup,
            otlp_metrics: config.otlp_metrics.is_some(),
            outgoing_payments: false,
        })
    }

    fn modules(ops: HostOperations) -> Result<Vec<&'static str>, billium_core::ProblemCode> {
        let catalog = ModuleManifest::packaged()?;
        let mut modules = vec!["platform", "ledger"];
        if ops.commercial {
            // Schedule correction also checks the usage gate.
            modules.extend(["usage", "rating", "schedule"]);
        }
        if ops.documents {
            modules.push("documents");
        }
        if modules.iter().any(|module| {
            catalog
                .prerequisites(module)
                .any(|dependency| !modules.contains(&dependency))
        }) {
            return Err(billium_core::ProblemCode::ModuleUnavailable);
        }
        Ok(modules)
    }

    pub(crate) fn remote(&self) -> bool {
        self.profile == "remote-billium"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commercial_and_document_routes_select_their_module_barriers()
    -> Result<(), billium_core::ProblemCode> {
        let ops = HostOperations {
            commercial: true,
            receivables: true,
            documents: true,
        };
        assert_eq!(
            Composition::modules(ops)?,
            [
                "platform",
                "ledger",
                "usage",
                "rating",
                "schedule",
                "documents"
            ]
        );
        Ok(())
    }
}
