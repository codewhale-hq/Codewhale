    fn backlog(manager: &SessionManager, count: usize) {
        let seed = SessionManager::new(manager.sessions_dir().to_path_buf())
            .unwrap()
            .for_resume();
        for index in 0..count {
            write_session_with_updated_at(
                &seed,
                &Uuid::new_v4().to_string(),
                Utc::now() - chrono::Duration::minutes((count - index) as i64),
            );
        }
    }

    fn archived(manager: &SessionManager) -> usize {
        manager
            .list_sessions()
            .unwrap()
            .iter()
            .filter(|session| session.archived)
            .count()
    }

    #[test]
    fn a_large_retention_backlog_drains_a_little_per_launch_and_per_save() {
        let tmp = tempdir().unwrap();
        let manager = SessionManager::new(tmp.path().join("sessions")).unwrap();
        backlog(&manager, MAX_SESSIONS + RETENTION_PER_LAUNCH + 20);

        assert_eq!(archived(&manager), 0);
        let scan_checks = std::sync::atomic::AtomicUsize::new(0);
        manager
            .scan_session_records_until(|_| true, catalog::CatalogRead::Headers, &|| {
                scan_checks.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                false
            })
            .unwrap();
        let before_archiving = 1 + scan_checks.into_inner() + 1;
        let checks_per_archive = 2;
        let stopped = SessionManager::new(tmp.path().join("sessions"))
            .unwrap()
            .with_housekeeping(Housekeeping::stopping_after(before_archiving + 3 * checks_per_archive));
        stopped.cleanup_old_sessions().unwrap();
        assert_eq!(archived(&manager), 3);

        manager.cleanup_old_sessions().unwrap();
        assert_eq!(archived(&manager), 3 + RETENTION_PER_LAUNCH);

        let session = create_saved_session(
            &[make_test_message("user", "Fix the login refresh")],
            "test-model",
            tmp.path(),
            0,
            None,
        );
        let quitting = SessionManager::new(tmp.path().join("sessions")).unwrap();
        quitting.housekeeping().stop();
        quitting.save_session(&session).unwrap();
        assert!(quitting.session_document_exists(&session.metadata.id));
        assert_eq!(archived(&manager), 3 + RETENTION_PER_LAUNCH);

        manager.save_session(&session).unwrap();
        assert_eq!(archived(&manager), 3 + RETENTION_PER_LAUNCH + RETENTION_PER_SAVE);
    }

    #[test]
    fn sessions_that_cannot_be_archived_do_not_stall_the_backlog() {
        let tmp = tempdir().unwrap();
        let manager = SessionManager::new(tmp.path().join("sessions")).unwrap();
        backlog(&manager, MAX_SESSIONS + RETENTION_PER_LAUNCH + 5);
        let sessions = manager.list_sessions().unwrap();
        let stuck: Vec<PathBuf> = sessions[MAX_SESSIONS..MAX_SESSIONS + RETENTION_PER_LAUNCH]
            .iter()
            .map(|session| manager.sessions_dir().join(format!("{}.json", session.id)))
            .collect();
        for path in &stuck {
            let text = fs::read_to_string(path).unwrap();
            fs::write(path, text.trim_end().strip_suffix('}').unwrap()).unwrap();
        }
        let before: Vec<Vec<u8>> = stuck.iter().map(|path| fs::read(path).unwrap()).collect();

        manager.cleanup_old_sessions().unwrap();

        assert_eq!(archived(&manager), 5);
        for (path, bytes) in stuck.iter().zip(before) {
            assert_eq!(fs::read(path).unwrap(), bytes);
        }
    }

    #[test]
    #[ignore = "writes several thousand session files"]
    fn a_first_launch_with_thousands_of_sessions_leaves_most_untouched() {
        let tmp = tempdir().unwrap();
        let manager = SessionManager::new(tmp.path().join("sessions")).unwrap();
        backlog(&manager, 3_500);
        let started = std::time::Instant::now();
        manager.cleanup_old_sessions().unwrap();
        println!("retention pass over 3500 sessions: {:?}", started.elapsed());
        assert_eq!(archived(&manager), RETENTION_PER_LAUNCH);

        let housekeeping = Housekeeping::default();
        let pass = SessionManager::new(tmp.path().join("sessions"))
            .unwrap()
            .with_housekeeping(housekeeping.clone());
        let worker = std::thread::spawn(move || pass.cleanup_old_sessions());
        std::thread::sleep(std::time::Duration::from_millis(50));
        let started = std::time::Instant::now();
        housekeeping.stop();
        worker.join().unwrap().unwrap();
        println!("retention stopped after {:?}", started.elapsed());

        for index in 0..60 {
            manager.cleanup_old_sessions().unwrap();
            if archived(&manager) >= 3_450 {
                println!("backlog drained after {} more launches", index + 1);
                break;
            }
        }
        for (label, saver) in [
            ("with retention", SessionManager::new(tmp.path().join("sessions")).unwrap()),
            (
                "retention left to the launch",
                SessionManager::new(tmp.path().join("sessions")).unwrap().for_resume(),
            ),
        ] {
            let mut session = create_saved_session(
                &[make_test_message("user", "Fix the login refresh")],
                "test-model",
                tmp.path(),
                0,
                None,
            );
            for save in ["first save", "next save"] {
                session.write_receipt = Some(match save {
                    "first save" => saver
                        .expect_absent_session(&session.metadata.id)
                        .unwrap(),
                    _ => saver
                        .capture_session_write_source(&session.metadata.id)
                        .unwrap(),
                });
                session.capture_publication(SessionWriteOwner::control()).unwrap();
                let started = std::time::Instant::now();
                saver.publish_session(&session).unwrap();
                println!("{label}, {save}: {:?}", started.elapsed());
            }
        }
    }
