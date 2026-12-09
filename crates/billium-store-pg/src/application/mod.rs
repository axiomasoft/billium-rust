/// Look up the fencing epoch for a feed command lease visible to the caller.
/// The key is the pinned feed protocol's opaque SHA-256 reference.
pub struct CommandLeaseEpoch(pub String);
