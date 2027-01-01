use super::*;
use asterune_collaborate_protocol::client::Account;

fn tokens(name: &str) -> Tokens {
    Tokens {
        access_token: format!("access-{name}"),
        refresh_token: format!("refresh-{name}"),
        expires_at_ms: u64::MAX,
        device: 7,
        account: Account {
            id: 3,
            name: name.to_owned(),
            email: None,
            colour: 2,
            role: asterune_collaborate_protocol::Role::Member,
        },
    }
}

#[test]
fn servers_and_sign_ins_are_remembered() {
    let directory = asterune_testkit::scratch("collaborate-hub-remembers");
    {
        let mut hub = CollaborateHub::load(Some(directory.clone()));
        hub.remember(Api::new("https://collaborate.example.com/").unwrap(), None);
        hub.server("https://collaborate.example.com")
            .unwrap()
            .tokens
            .set(Some(tokens("Ana")));
    }
    let hub = CollaborateHub::load(Some(directory.clone()));
    assert_eq!(hub.servers().len(), 1);
    assert_eq!(hub.servers()[0].url, "https://collaborate.example.com");
    assert_eq!(
        hub.account("https://collaborate.example.com")
            .map(|account| account.name),
        Some("Ana".to_owned())
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(directory.join("credentials.json"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn sign_out_clears_tokens() {
    let directory = asterune_testkit::scratch("collaborate-hub-sign-out");
    {
        let mut hub = CollaborateHub::load(Some(directory.clone()));
        hub.remember(Api::new("http://127.0.0.1:9").unwrap(), None);
        let url = hub.servers()[0].url.clone();
        hub.server(&url).unwrap().tokens.set(Some(tokens("Mia")));
        hub.projects.insert(url.clone(), Vec::new());
        hub.members.insert(url.clone(), Vec::new());
        hub.invites.insert(url.clone(), Vec::new());
        hub.sign_out(&format!("{url}/"));
        assert!(hub.account(&url).is_none());
        assert!(hub.projects.is_empty());
        assert!(hub.members.is_empty());
        assert!(hub.invites.is_empty());
    }
    let hub = CollaborateHub::load(Some(directory.clone()));
    assert!(hub.account(&hub.servers()[0].url).is_none());
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn project_window_creates_hub_after_home() {
    fresh_hub_for_test();
    let home = hub();
    let (finish, finished) = channel::<()>();
    home.borrow_mut().job("clone:game".into(), move || {
        let _ = finished.recv();
        Done::Cloned(Ok("game".into()))
    });
    assert!(!leave_home(), "the clone is under way");
    assert!(Rc::ptr_eq(&hub(), &home));
    drop(finish);
    while !home.borrow_mut().pump() {
        std::thread::yield_now();
    }
    assert!(home.borrow().cloned.is_some());
    assert!(leave_home());
    assert_eq!(hub().borrow().cloned, None);
}

#[test]
fn invite_links_must_be_invites() {
    let mut hub = CollaborateHub::load(None);
    assert!(
        hub.inspect_invite("https://example.com/not-an-invite")
            .is_err()
    );
    assert!(hub.busy.is_empty());
}
