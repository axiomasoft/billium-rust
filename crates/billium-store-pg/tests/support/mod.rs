use billium_store_pg::{BillingSchema, PgStore, migrate_platform};
use billium_testkit::TestPg19;
use sqlx::{
    Connection, PgConnection, PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use std::error::Error;

pub(super) const TENANT: &str = "ten_01J00000000000000000000000";

/// Each integration binary owns one TestPg19 and runs the actual versioned migrations.
pub(super) struct Fixture {
    app: PgConnectOptions,
    schema: BillingSchema,
}

impl Fixture {
    pub(super) async fn install(pg: &TestPg19) -> Result<Self, Box<dyn Error>> {
        let owner: PgConnectOptions = pg.admin_url().parse()?;
        let mut connection = PgConnection::connect_with(&owner).await?;
        sqlx::query("CREATE ROLE billium_app LOGIN PASSWORD 'fixture' NOSUPERUSER NOBYPASSRLS")
            .execute(&mut connection)
            .await?;
        let schema = BillingSchema::new("billing_test")?;
        migrate_platform(connection, &schema).await?;
        let app = owner.username("billium_app").password("fixture");
        Ok(Self { app, schema })
    }

    pub(super) async fn connect(&self) -> Result<(PgPool, PgStore), sqlx::Error> {
        let pool = PgPoolOptions::new()
            .max_connections(1)
            .connect_with(self.app.clone())
            .await?;
        Ok((pool.clone(), PgStore::new(pool, self.schema.clone())))
    }
}
