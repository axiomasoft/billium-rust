use billium_core::{PrefixedUlid, ProblemCode};

/// Billing coordinates supplied by trusted admission. Legacy installation and seller
/// references are opaque identifiers. The internal tenant identifier is a prefixed ULID.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TenantScope {
    pub(crate) tenant: PrefixedUlid,
    pub(crate) installation: String,
    pub(crate) seller: String,
    pub(crate) environment: String,
}

impl TenantScope {
    /// Validates the complete RLS prologue before a connection is checked out.
    pub fn new(
        tenant: &str,
        installation: &str,
        seller: &str,
        environment: &str,
    ) -> Result<Self, ProblemCode> {
        let tenant = PrefixedUlid::parse_with_prefix("ten", tenant)
            .map_err(|_| ProblemCode::ValidationInvalid)?;
        for value in [installation, seller] {
            if !(1..=200).contains(&value.chars().count()) || value.contains('\0') {
                return Err(ProblemCode::ValidationInvalid);
            }
        }
        if !matches!(environment, "test" | "live") {
            return Err(ProblemCode::ValidationInvalid);
        }
        Ok(Self {
            tenant,
            installation: installation.to_owned(),
            seller: seller.to_owned(),
            environment: environment.to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_the_trusted_scope_before_checkout() {
        let tenant = "ten_01J00000000000000000000000";
        assert!(TenantScope::new(tenant, "inst", "seller-a", "test").is_ok());
        assert!(TenantScope::new(tenant, "inst", "seller-a", "live").is_ok());
        for (tenant, installation, seller, environment) in [
            ("sel_01J00000000000000000000000", "inst", "seller-a", "test"),
            (tenant, "", "seller-a", "test"),
            (tenant, "inst", "", "test"),
            (tenant, "inst", "seller-a", ""),
            (tenant, "in\0st", "seller-a", "test"),
        ] {
            assert_eq!(
                TenantScope::new(tenant, installation, seller, environment),
                Err(ProblemCode::ValidationInvalid)
            );
        }
    }
}
