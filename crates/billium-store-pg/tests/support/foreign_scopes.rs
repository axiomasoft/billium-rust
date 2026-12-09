use billium_core::ProblemCode;
use billium_store_pg::TenantScope;

/// Vary each PostgreSQL policy dimension independently.
pub(super) fn foreign_scopes(scope: &TenantScope) -> Result<[TenantScope; 4], ProblemCode> {
    let (tenant, installation, seller, environment) = scope.parts();
    Ok([
        TenantScope::new(
            "ten_01J00000000000000000000009",
            installation,
            seller,
            environment,
        )?,
        TenantScope::new(tenant, "foreign-installation", seller, environment)?,
        TenantScope::new(tenant, installation, "seller-b", environment)?,
        TenantScope::new(tenant, installation, seller, "live")?,
    ])
}
