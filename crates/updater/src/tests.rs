use super::*;

struct LocalRelease {
    old: PathBuf,
    new: PathBuf,
}

impl Releases for LocalRelease {
    async fn stage(
        &self,
        active: &Path,
        _: &Path,
        rejected: Option<&str>,
    ) -> Result<Option<Candidate>> {
        Ok(
            (active == self.old && rejected.is_none()).then(|| Candidate {
                directory: self.new.clone(),
                version: "2.2.0".into(),
            }),
        )
    }
}

#[test]
#[ignore = "invoked as the fixture worker by handoff_and_rollback"]
fn worker_fixture() {
    let root = PathBuf::from(std::env::var_os("FIXTURE_ROOT").unwrap());
    let control = PathBuf::from(std::env::var_os("FIXTURE_CONTROL").unwrap());
    let scenario = std::env::var("FIXTURE_SCENARIO").unwrap();
    let is_old = std::env::var("FIXTURE_VERSION").unwrap() == "old";
    let pid = std::process::id().to_string();
    let db = Connection::open(root.join("test.db")).unwrap();
    if is_old {
        db.execute("CREATE TABLE IF NOT EXISTS messages(message TEXT)", [])
            .unwrap();
        fs::write(control.join("ready"), &pid).unwrap();
        if root.join("old-started").exists() {
            fs::write(root.join("restored"), "").unwrap();
            return;
        }
        fs::write(root.join("old-started"), "").unwrap();
        let until = std::time::Instant::now() + Duration::from_secs(8);
        while !marked(&control, "request", std::process::id()).unwrap() {
            assert!(std::time::Instant::now() < until);
            std::thread::sleep(Duration::from_millis(25));
        }
        match scenario.as_str() {
            "crash" => std::process::exit(3),
            "normal-stop" => (),
            "stale-pid" => fs::write(control.join("idle"), "0").unwrap(),
            _ => fs::write(control.join("idle"), &pid).unwrap(),
        }
    } else {
        assert!(control.join("trial").exists());
        db.execute("INSERT INTO messages VALUES ('accepted')", [])
            .unwrap();
        if scenario == "ready" {
            fs::write(control.join("ready"), &pid).unwrap();
        }
        std::process::exit(7)
    }
}

#[tokio::test]
async fn handoff_and_rollback() {
    for scenario in ["crash", "normal-stop", "stale-pid", "bad", "ready"] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let old = root.join("old");
        let new = root.join("new");
        let db = root.join("test.db");
        let releases = LocalRelease {
            old: old.clone(),
            new: new.clone(),
        };
        let launch = |bundle: &Path, control: &Path| {
            let mut c = Command::new(std::env::current_exe().unwrap());
            c.args(["--ignored", "--exact", "tests::worker_fixture"])
                .env("FIXTURE_ROOT", root)
                .env("FIXTURE_CONTROL", control)
                .env("FIXTURE_VERSION", bundle.file_name().unwrap())
                .env("FIXTURE_SCENARIO", scenario)
                .stdout(std::process::Stdio::null());
            c
        };
        let result = supervise(
            Role::Server,
            &db,
            root,
            &old,
            &releases,
            launch,
            std::future::pending(),
        )
        .await
        .unwrap();
        let rows: usize = Connection::open(&db)
            .unwrap()
            .query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0))
            .unwrap();
        let record = root.join("current.json");
        assert_eq!(root.join("restored").exists(), scenario == "bad");
        match scenario {
            "ready" => {
                assert_eq!((result, rows), (7, 1));
                assert_eq!(
                    serde_json::from_reader::<_, Selection>(fs::File::open(record).unwrap())
                        .unwrap()
                        .active,
                    new
                );
            }
            "bad" => {
                assert_eq!((result, rows), (0, 0));
                let saved: Selection =
                    serde_json::from_reader(fs::File::open(record).unwrap()).unwrap();
                assert_eq!(saved.active, old);
                assert_eq!(saved.rejected.as_deref(), Some("2.2.0"));
            }
            _ => {
                assert!(!record.exists());
                assert_eq!(rows, 0);
                assert_eq!(result, if scenario == "crash" { 3 } else { 0 });
            }
        }
    }
}
