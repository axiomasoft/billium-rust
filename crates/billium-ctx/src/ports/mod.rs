use crate::domain::AstFacts;

pub(crate) type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub(crate) trait FactRepository {
    fn index_sources(&self) -> Result<AstFacts>;
    fn publish(&self, facts: &AstFacts) -> Result<()>;
    fn read(&self) -> Result<Vec<u8>>;
}
