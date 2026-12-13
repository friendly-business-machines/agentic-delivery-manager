//! Adapted return type only: the pre-decode version gate from baseline 495872c,
//! src/run_store/mod.rs::load. No current-reader version constant is referenced.
//! Full committed-reader behavior was also exercised separately; see README.md.
pub fn check(db: &rusqlite::Connection) -> Result<(), String> {
    let version: u32 = db
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .map_err(|e| e.to_string())?;
    if version != 1 {
        return Err("unsupported run-store version".into());
    }
    Ok(())
}
