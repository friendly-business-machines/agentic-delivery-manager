use rusqlite::Connection;

#[tokio::test]
async fn bundled_sqlite_transactions_run_off_the_async_scheduler() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("compat.sqlite3");
    tokio::task::spawn_blocking(move || {
        let mut db = Connection::open(&path).unwrap();
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; CREATE TABLE events (id INTEGER PRIMARY KEY, value TEXT NOT NULL);").unwrap();
        {
            let tx = db.transaction().unwrap();
            tx.execute("INSERT INTO events VALUES (1, 'committed')", []).unwrap();
            tx.commit().unwrap();
        }
        {
            let tx = db.transaction().unwrap();
            tx.execute("INSERT INTO events VALUES (2, 'rolled back')", []).unwrap();
        }
        let reader = Connection::open(&path).unwrap();
        assert_eq!(reader.query_row("SELECT COUNT(*) FROM events", [], |row| row.get::<_, u64>(0)).unwrap(), 1);
        assert_eq!(reader.query_row("PRAGMA synchronous", [], |row| row.get::<_, u32>(0)).unwrap(), 2);
    }).await.unwrap();
}
