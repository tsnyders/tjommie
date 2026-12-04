//! The rules for a Claude sign-in that is finished by pasting a code: which link may be opened, and what a pasted code
//! looks like. The daemon applies both; a client repeats the link rule before it opens one. Rust only: no zod schema says
//! this.

use protocol::accounts::{
    RemoteClaudeSignIn, RemoteSignInMode, SignInCode, claude_sign_in_page, claude_sign_in_state,
};

const PAGE: &str = "https://claude.com/cai/oauth/authorize";
const OTHER_PAGE: &str = "https://claude.ai/oauth/authorize";

fn challenge() -> String {
    "c".repeat(43)
}

fn state() -> String {
    "s-_0".repeat(10) + "abc"
}

/// The parameters of the link Claude Code prints when asked for the full one.
fn parameters() -> Vec<(&'static str, String)> {
    vec![
        ("code", "true".into()),
        ("client_id", "00000000-1111-2222-3333-444444abcdef".into()),
        ("response_type", "code".into()),
        (
            "redirect_uri",
            "https%3A%2F%2Fplatform.claude.com%2Foauth%2Fcode%2Fcallback".into(),
        ),
        ("scope", "user%3Aprofile+user%3Ainference".into()),
        ("code_challenge", challenge()),
        ("code_challenge_method", "S256".into()),
        ("state", state()),
    ]
}

fn link(page: &str, parameters: &[(&str, String)]) -> String {
    let query: Vec<String> = parameters
        .iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect();
    format!("{page}?{}", query.join("&"))
}

#[test]
fn accepts_the_full_link_on_either_sign_in_page_and_reads_its_state() {
    for page in [PAGE, OTHER_PAGE] {
        let link = link(page, &parameters());
        assert!(claude_sign_in_page(&link), "{link}");
        assert_eq!(claude_sign_in_state(&link), Some(state()), "{link}");
    }
    let mut more = parameters();
    more.push(("orgUUID", "00000000-1111-2222-3333-444444abcdef".into()));
    more.push(("login_hint", "alex%40example.test".into()));
    more.push(("login_method", "sso".into()));
    assert_eq!(claude_sign_in_state(&link(PAGE, &more)), Some(state()));
}

#[test]
fn refuses_every_address_but_the_two_sign_in_pages_exactly() {
    let good = link(PAGE, &parameters());
    let query = good.split_once('?').unwrap().1;
    for page in [
        "http://claude.com/cai/oauth/authorize",
        "HTTPS://claude.com/cai/oauth/authorize",
        "https://CLAUDE.com/cai/oauth/authorize",
        "https://claude.com.example.test/cai/oauth/authorize",
        "https://example.test/cai/oauth/authorize",
        "https://claude.com@example.test/cai/oauth/authorize",
        "https://someone@claude.com/cai/oauth/authorize",
        "https://claude.com:443/cai/oauth/authorize",
        "https://claude.com/oauth/authorize",
        "https://claude.ai/cai/oauth/authorize",
        "https://claude.com/cai/oauth/authorize/more",
        "https://claude.com/cai/oauth/authorized",
        "https://claude.com/cai/oauth/../oauth/authorize",
        "https://cl\u{430}ude.com/cai/oauth/authorize",
        "file:///claude.com/cai/oauth/authorize",
    ] {
        let link = format!("{page}?{query}");
        assert!(!claude_sign_in_page(&link), "{link}");
        assert_eq!(claude_sign_in_state(&link), None, "{link}");
    }
    for link in [
        format!("{good}#fragment"),
        format!("{good} "),
        format!(" {good}"),
        format!("{good}&x=a b"),
        format!("{good}\n"),
        format!("{good}&x=\\\\example.test"),
        format!("{good}&x=\u{1b}[0m"),
        format!("{good}&x=\u{e9}"),
        format!("{good}&x={}", "a".repeat(2048)),
        String::new(),
    ] {
        assert!(!claude_sign_in_page(&link), "{link:?}");
        assert_eq!(claude_sign_in_state(&link), None, "{link:?}");
    }
}

#[test]
fn bounds_a_link_at_2048_characters() {
    let good = link(PAGE, &parameters()) + "&x=";
    let longest = format!("{good}{}", "a".repeat(2048 - good.len()));
    assert!(claude_sign_in_page(&longest));
    assert_eq!(claude_sign_in_state(&longest), Some(state()));
    assert!(!claude_sign_in_page(&format!("{longest}a")));
}

#[test]
fn reads_no_state_from_the_short_link_or_from_a_link_without_exactly_the_pasted_code_parameters() {
    // Claude Code's packed link, printed when the full one isn't asked for: a sign-in page, but nothing to check a code by.
    let short = format!("{OTHER_PAGE}?AbCd0123_-packed");
    assert!(claude_sign_in_page(&short));
    assert_eq!(claude_sign_in_state(&short), None);
    assert_eq!(claude_sign_in_state(PAGE), None);

    for required in [
        "code",
        "client_id",
        "response_type",
        "redirect_uri",
        "code_challenge",
        "code_challenge_method",
        "state",
    ] {
        let without: Vec<_> = parameters()
            .into_iter()
            .filter(|(name, _)| *name != required)
            .collect();
        assert_eq!(
            claude_sign_in_state(&link(PAGE, &without)),
            None,
            "without {required}"
        );
        let mut twice = parameters();
        let repeated = twice
            .iter()
            .find(|(name, _)| *name == required)
            .unwrap()
            .clone();
        twice.push(repeated);
        assert_eq!(
            claude_sign_in_state(&link(PAGE, &twice)),
            None,
            "{required} twice"
        );
    }
    for (name, value) in [
        ("code", "false".to_string()),
        ("client_id", "not-a-client".to_string()),
        (
            "client_id",
            "00000000-1111-2222-3333-444444abcdeg".to_string(),
        ),
        ("response_type", "token".to_string()),
        (
            "redirect_uri",
            "http%3A%2F%2Flocalhost%3A1234%2Fcallback".to_string(),
        ),
        (
            "redirect_uri",
            "https%3A%2F%2Fexample.test%2Foauth%2Fcode%2Fcallback".to_string(),
        ),
        ("code_challenge", "c".repeat(42)),
        ("code_challenge", "c".repeat(44)),
        ("code_challenge_method", "plain".to_string()),
        ("state", "s".repeat(42)),
        ("state", "s".repeat(44)),
        ("state", format!("{}.", "s".repeat(42))),
        ("state", format!("{}%23", "s".repeat(42))),
    ] {
        let mut changed = parameters();
        changed
            .iter_mut()
            .find(|(other, _)| *other == name)
            .unwrap()
            .1 = value.clone();
        assert_eq!(
            claude_sign_in_state(&link(PAGE, &changed)),
            None,
            "{name}={value}"
        );
    }
}

fn parts(text: &str) -> Option<(String, String)> {
    SignInCode::new(text)
        .unwrap()
        .parts()
        .map(|(code, state)| (code.to_string(), state.to_string()))
}

#[test]
fn reads_a_pasted_code_as_a_code_and_a_state_around_one_hash() {
    let both = Some(("abc-DEF_123".to_string(), "ghi".to_string()));
    assert_eq!(parts("abc-DEF_123#ghi"), both);
    assert_eq!(parts("  abc-DEF_123#ghi\r\n"), both);
    let longest = format!("{}#b", "a".repeat(2046));
    assert!(parts(&longest).is_some());
    for bad in [
        "".to_string(),
        "   ".to_string(),
        "abc".to_string(),
        "123456".to_string(),
        "#ghi".to_string(),
        "abc#".to_string(),
        "#".to_string(),
        "a#b#c".to_string(),
        "abc def#ghi".to_string(),
        "abc#gh i".to_string(),
        "abc#ghi\nxyz#q".to_string(),
        "abc#gh\u{e9}".to_string(),
        "abc#gh\u{0}".to_string(),
        "https://platform.claude.com/oauth/code/callback?code=abc#a b".to_string(),
        format!("{}#b", "a".repeat(2047)),
    ] {
        assert_eq!(parts(&bad), None, "{bad:?}");
    }
}

#[test]
fn reads_no_code_from_a_pasted_web_address() {
    for address in [
        "https://platform.claude.com/oauth/code/callback?code=abc#ghi",
        "  https://claude.com/cai/oauth/authorize?code=true#ghi\r\n",
        "claude://callback#ghi",
        "abc#https://example.test/",
    ] {
        assert_eq!(parts(address), None, "{address:?}");
    }
}

#[test]
fn a_started_sign_in_never_shows_its_link_in_debug_output() {
    let link = link(PAGE, &parameters());
    let started = RemoteClaudeSignIn {
        attempt_id: "synthetic-attempt".into(),
        authorize_url: link.clone(),
        mode: RemoteSignInMode::PasteCode,
    };
    let shown = format!("{started:?} {started:#?}");
    assert!(shown.contains("synthetic-attempt"), "{shown}");
    for secret in ["claude.com", &state(), &challenge()] {
        assert!(!shown.contains(secret), "{shown}");
    }
    // The client still gets the link.
    let sent = serde_json::to_value(&started).unwrap();
    assert_eq!(sent["authorizeUrl"], link.as_str());
}

#[test]
fn bounds_a_pasted_code_before_it_reaches_the_daemon() {
    assert!(SignInCode::new("a".repeat(4096)).is_ok());
    assert!(SignInCode::new("a".repeat(4097)).is_err());
}
