use super::*;
use std::collections::BTreeSet;

#[test]
fn php_route_matrix() {
    let donor: Value = serde_json::from_str(include_str!(
        "../../../../contracts/reference/billium/specs/server/openapi.v1.json"
    ))
    .unwrap();
    let installed: Vec<_> = donor["x-billium-installed-routes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| (row["path"].as_str().unwrap(), row["name"].as_str().unwrap()))
        .collect();
    assert_eq!(
        routes()
            .map(|(path, route)| (path, route.name.as_str()))
            .collect::<Vec<_>>(),
        installed
    );
    let mut bindings = LegacyBindings::default();
    for (_, route) in routes().filter(|(_, route)| !builtin(&route.name)) {
        bindings
            .bind(&route.name, |_, _| {
                Box::pin(async { unreachable!("matrix only binds routes") })
            })
            .unwrap();
    }
    let expected = donor["paths"].as_object().unwrap();
    assert_eq!(routes().count(), 24);
    for (path, route) in routes() {
        let donor = &expected[path][if route.schema.is_none() {
            "get"
        } else {
            "post"
        }];
        assert_eq!(json!(route.schema), donor["x-billium-request-schema"]);
        assert_eq!(json!(route.statuses), donor["x-billium-statuses"]);
        assert_eq!(
            json!(route.idempotency_header),
            donor["x-billium-idempotency-header"]
        );
    }
    // routes/http.php branches with all legal module ports bound.
    let observations = BTreeSet::from(["payment.observation.v1"]);
    let remote_only = BTreeSet::from([
        "payment.execute.v1",
        "payment.refund.v1",
        "payment.authorize.v1",
        "payment.capture.v1",
        "payment.void_authorization.v1",
        "payment.cancel.v1",
        "payment.find.v1",
        "collection.authorize.v1",
    ]);
    for profile in [
        HttpProfile::EmbeddedCommerz,
        HttpProfile::LedgerOnly,
        HttpProfile::StandaloneBillium,
        HttpProfile::RemoteBillium,
    ] {
        for (path, route) in routes() {
            let schema = route.schema.as_deref().unwrap_or_default();
            let expected = match profile {
                HttpProfile::StandaloneBillium => false,
                HttpProfile::RemoteBillium => !observations.contains(schema),
                _ => !remote_only.contains(schema),
            };
            assert_eq!(
                available(profile, route, |name| bindings.0.contains_key(name)),
                expected,
                "{profile:?} {path}"
            );
            assert_eq!(
                available(profile, route, |_| false),
                expected && builtin(&route.name)
            );
        }
    }
}
