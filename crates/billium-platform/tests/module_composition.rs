//! Composition and lifecycle scenarios from Billium a3910f4.
use billium_platform::{
    InstallationConfig, ModuleManifest, ModuleState, OperationClass, SchemaCheckpoint,
};
use std::collections::BTreeMap;

#[test]
fn every_supported_composition_enforces_its_required_and_forbidden_members() {
    // ModuleCompositionTest::test_every_supported_composition_has_a_valid_example.
    let manifest = ModuleManifest::packaged().unwrap();
    let base_ports = [
        "FinancialAuthorityEvidence",
        "AuthContext",
        "SellerContext",
        "AuthorizationVerdict",
        "FinancialSessionAdmission",
    ];
    let mut execution_ports = base_ports.to_vec();
    execution_ports.extend([
        "PaymentDrivers",
        "WriterAdmission",
        "DispatchEgress",
        "MerchantCredentials",
        "ProviderAbsenceVerifier",
        "ExecutionOriginResolver",
        "AdapterQualification",
        "ExecutionReadiness",
        "CollectionConsentGuard",
    ]);
    let minimal = ["platform", "ledger"];
    let remote = ["platform", "ledger", "execution"];
    let standalone = ["platform", "ledger", "execution", "collection"];
    let embedded = ["platform", "ledger", "usage"];
    for (profile, server, ports, modules) in [
        ("embedded-commerz", false, &base_ports[..], &embedded[..]),
        ("standalone-billium", false, &execution_ports, &standalone),
        ("remote-billium", true, &execution_ports, &remote),
        ("ledger-only", true, &base_ports, &minimal),
    ] {
        let mut cfg = InstallationConfig {
            composition: profile,
            modules,
            server,
            ports,
        };
        assert_eq!(manifest.check(&cfg).unwrap(), modules);
        let violation = match profile {
            "embedded-commerz" => {
                cfg.modules = &remote;
                "module.composition_forbidden"
            }
            "ledger-only" => {
                cfg.ports = &execution_ports;
                "module.port_forbidden"
            }
            "remote-billium" => {
                cfg.server = false;
                "module.composition_required"
            }
            _ => {
                cfg.server = true;
                "module.composition_forbidden"
            }
        };
        assert!(
            manifest
                .check(&cfg)
                .unwrap_err()
                .iter()
                .any(|finding| finding.code == violation)
        );
    }
}

#[test]
fn source_checkpoint_and_disabled_operation_classes_are_independent() {
    let manifest = ModuleManifest::packaged().unwrap();
    let stale = SchemaCheckpoint {
        version: 3,
        applied: BTreeMap::new(),
    };
    let read = manifest.check_schema("execution", &stale, false);
    let write = manifest.check_schema("execution", &stale, true);
    assert_eq!(read[0].code, "module.schema_read_unsupported");
    assert_eq!(write[1].code, "module.schema_write_unsupported");
    assert_eq!(write[2].code, "module.migration_unapplied");

    use ModuleState::{Draining, RecoveryOnly};
    use OperationClass::{NewIntent, OriginalOwnerRefund};
    assert!(manifest.admits("execution", Draining, OriginalOwnerRefund));
    assert!(!manifest.admits("execution", RecoveryOnly, OriginalOwnerRefund));
    assert!(!manifest.admits("execution", Draining, NewIntent));
}
