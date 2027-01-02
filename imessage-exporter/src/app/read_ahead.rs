/*!
 Background reading that loads the database into the system's file cache.
*/

use std::{
    fs::File,
    io::{self, BufReader},
    mem::ManuallyDrop,
    path::PathBuf,
    thread::{Builder, JoinHandle},
};

/// Bytes requested by each read.
const CHUNK_SIZE: usize = 1024 * 1024;

/// Read the file at `path` from start to end on a background thread and discard
/// the data, so that later reads come from the system's file cache. The thread
/// returns the number of bytes it read.
///
/// Building the caches and exporting messages both read pages scattered across
/// the database, and wait for the disk at each page that is not cached. One pass
/// in file order is faster.
///
/// The file stays open until the process exits, so call this once per process.
pub fn read_ahead(path: PathBuf) -> io::Result<JoinHandle<io::Result<u64>>> {
    Builder::new()
        .name("read-ahead".to_string())
        .spawn(move || {
            // Never close this handle. On Unix, closing any handle to a file
            // releases every POSIX lock the process holds on that file, including
            // SQLite's, and another process could then change the database during
            // the export.
            let file = ManuallyDrop::new(File::open(path)?);
            let mut reader = BufReader::with_capacity(CHUNK_SIZE, &*file);
            io::copy(&mut reader, &mut io::sink())
        })
}

#[cfg(test)]
mod tests {
    use std::{env, fs::metadata, path::Path, process::Command, time::Duration};

    use imessage_database::{
        rusqlite::{Connection, ErrorCode},
        tables::table::get_connection,
    };

    use super::read_ahead;
    use crate::app::test_dir::unique_test_dir;

    /// Names the database for the child process to lock.
    const CHILD_DB: &str = "READ_AHEAD_TEST_DB";

    /// Return `true` when another process cannot lock the database at `path`.
    /// POSIX locks do not conflict within one process.
    fn is_locked(path: &Path) -> bool {
        Command::new(env::current_exe().unwrap())
            .args(["--exact", "app::read_ahead::tests::child_cannot_lock"])
            .env(CHILD_DB, path)
            .output()
            .unwrap()
            .status
            .success()
    }

    /// Body of the child process. Does nothing in an ordinary test run.
    #[test]
    fn child_cannot_lock() {
        let Some(path) = env::var_os(CHILD_DB) else {
            return;
        };
        let db = Connection::open(path).unwrap();
        db.busy_timeout(Duration::ZERO).unwrap();
        let refused = db.execute_batch("BEGIN EXCLUSIVE").unwrap_err();
        assert_eq!(refused.sqlite_error_code(), Some(ErrorCode::DatabaseBusy));
    }

    /// Use a rollback journal: in WAL mode, the `-shm` file's locks also protect a
    /// reader, and would hide a lost lock on the database itself.
    #[test]
    fn keeps_other_processes_locked_out() {
        let path = unique_test_dir("read-ahead").join("chat.db");
        let db = Connection::open(&path).unwrap();
        db.execute_batch("CREATE TABLE message (text); INSERT INTO message VALUES ('hi');")
            .unwrap();
        db.close().unwrap();

        // Hold a read transaction open, as the export's message query does
        let db = get_connection(&path).unwrap();
        db.execute_batch("BEGIN; SELECT * FROM message;").unwrap();
        assert!(is_locked(&path), "not locked before reading ahead");

        let read = read_ahead(path.clone()).unwrap().join().unwrap().unwrap();
        assert_eq!(read, metadata(&path).unwrap().len());
        assert!(is_locked(&path), "reading ahead released the lock");

        // The child can take the lock, so the refusals above came from ours
        db.close().unwrap();
        assert!(!is_locked(&path), "locked without a reader");
    }
}
