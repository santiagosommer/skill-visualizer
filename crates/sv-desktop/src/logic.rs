pub const STARTUP_LIMIT: usize = 1024;

#[derive(Debug, PartialEq, Eq)]
pub enum Handshake {
    Pending,
    Url(String),
    Invalid,
    NoAddress,
    Closed,
}

pub fn parse_handshake(buffer: &[u8], ended: bool) -> Handshake {
    if let Some(newline) = buffer.iter().position(|byte| *byte == 0x0A) {
        let line = String::from_utf8_lossy(&buffer[..newline]).into_owned();
        return if valid_app_url(&line) {
            Handshake::Url(line)
        } else {
            Handshake::Invalid
        };
    }
    if buffer.len() > STARTUP_LIMIT {
        Handshake::NoAddress
    } else if ended {
        Handshake::Closed
    } else {
        Handshake::Pending
    }
}

pub fn valid_app_url(line: &str) -> bool {
    let Some(port) = line
        .strip_prefix("http://127.0.0.1:")
        .and_then(|rest| rest.strip_suffix('/'))
    else {
        return false;
    };
    if port.is_empty() || !port.bytes().all(|byte| byte.is_ascii_digit()) {
        return false;
    }
    match port.parse::<u32>() {
        Ok(number) => (1..=65535).contains(&number) && number.to_string() == port,
        Err(_) => false,
    }
}

pub fn data_directory_override(
    environment_has_data: bool,
    preference: Option<&str>,
) -> Option<String> {
    if environment_has_data {
        return None;
    }
    preference
        .filter(|directory| directory.starts_with('/'))
        .map(str::to_owned)
}

pub fn is_app_page(app_url: Option<&str>, url: Option<&str>) -> bool {
    match (app_url, url) {
        (Some(app), Some(url)) => url.split('#').next() == Some(app),
        _ => false,
    }
}

fn scheme(url: &str) -> Option<String> {
    let (scheme, _) = url.split_once(':')?;
    let mut characters = scheme.chars();
    let first = characters.next()?;
    if !first.is_ascii_alphabetic()
        || !characters.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    {
        return None;
    }
    Some(scheme.to_ascii_lowercase())
}

fn host_present(url: &str) -> bool {
    let Some((_, rest)) = url.split_once("://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = authority.rsplit('@').next().unwrap_or("");
    let host = if host_port.starts_with('[') {
        host_port.split(']').next().map(|h| &h[1..]).unwrap_or("")
    } else {
        host_port.split(':').next().unwrap_or("")
    };
    !host.is_empty()
}

pub struct LinkAction<'a> {
    pub link_activated: bool,
    pub source_is_main_frame: bool,
    pub source_url: Option<&'a str>,
    pub target_url: Option<&'a str>,
}

pub fn external_link<'a>(app_url: Option<&str>, action: &LinkAction<'a>) -> Option<&'a str> {
    if !action.link_activated
        || !action.source_is_main_frame
        || !is_app_page(app_url, action.source_url)
    {
        return None;
    }
    let url = action.target_url?;
    if is_app_page(app_url, Some(url)) {
        return None;
    }
    let scheme = scheme(url)?;
    if !matches!(scheme.as_str(), "http" | "https") || !host_present(url) {
        return None;
    }
    Some(url)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Target {
    NewWindow,
    MainFrame,
    OtherFrame,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    Allow,
    Cancel,
    CancelAndOpen(String),
}

pub fn decide_navigation(
    app_url: Option<&str>,
    target: Target,
    request_url: Option<&str>,
    action: &LinkAction<'_>,
) -> Decision {
    match target {
        Target::NewWindow => {
            if external_link(app_url, action).is_none() {
                Decision::Cancel
            } else {
                Decision::Allow
            }
        }
        Target::MainFrame if is_app_page(app_url, request_url) => Decision::Allow,
        Target::MainFrame => match external_link(app_url, action) {
            Some(url) => Decision::CancelAndOpen(url.to_owned()),
            None => Decision::Cancel,
        },
        Target::OtherFrame => Decision::Cancel,
    }
}

pub fn response_allowed(
    is_main_frame: bool,
    app_url: Option<&str>,
    url: Option<&str>,
    status: Option<isize>,
    mime: Option<&str>,
) -> bool {
    is_main_frame && is_app_page(app_url, url) && status == Some(200) && mime == Some("text/html")
}

#[cfg(test)]
mod tests {
    use super::*;

    const APP: &str = "http://127.0.0.1:4317/";

    fn link<'a>(target: &'a str) -> LinkAction<'a> {
        LinkAction {
            link_activated: true,
            source_is_main_frame: true,
            source_url: Some(APP),
            target_url: Some(target),
        }
    }

    #[test]
    fn handshake_accepts_only_the_exact_loopback_url() {
        assert_eq!(
            parse_handshake(b"http://127.0.0.1:4317/\n", false),
            Handshake::Url(APP.into())
        );
        for line in [
            "http://127.0.0.1:04317/\n",
            "http://127.0.0.1:0/\n",
            "http://127.0.0.1:65536/\n",
            "http://127.0.0.1:4317\n",
            "http://localhost:4317/\n",
            "https://127.0.0.1:4317/\n",
            "http://127.0.0.1:4317/x\n",
            " http://127.0.0.1:4317/\n",
            "http://127.0.0.1:4317/\r\n",
            "http://127.0.0.1:+1/\n",
            "\n",
        ] {
            assert_eq!(parse_handshake(line.as_bytes(), false), Handshake::Invalid);
        }
    }

    #[test]
    fn handshake_waits_overflows_and_detects_closed_pipes() {
        assert_eq!(
            parse_handshake(b"http://127.0.0", false),
            Handshake::Pending
        );
        assert_eq!(parse_handshake(b"http://127.0.0", true), Handshake::Closed);
        assert_eq!(
            parse_handshake(&vec![b'a'; STARTUP_LIMIT + 1], false),
            Handshake::NoAddress
        );
        assert_eq!(
            parse_handshake(&vec![b'a'; STARTUP_LIMIT], false),
            Handshake::Pending
        );
        let mut late = vec![b'a'; STARTUP_LIMIT + 1];
        late.push(b'\n');
        assert_eq!(parse_handshake(&late, false), Handshake::Invalid);
    }

    #[test]
    fn data_directory_environment_wins_over_preference() {
        assert_eq!(data_directory_override(true, Some("/data")), None);
        assert_eq!(
            data_directory_override(false, Some("/data")),
            Some("/data".into())
        );
        assert_eq!(data_directory_override(false, Some("relative")), None);
        assert_eq!(data_directory_override(false, Some("")), None);
        assert_eq!(data_directory_override(false, None), None);
    }

    #[test]
    fn app_page_ignores_only_the_fragment() {
        assert!(is_app_page(Some(APP), Some(APP)));
        assert!(is_app_page(Some(APP), Some("http://127.0.0.1:4317/#a")));
        assert!(!is_app_page(Some(APP), Some("http://127.0.0.1:4317/?a=1")));
        assert!(!is_app_page(Some(APP), Some("http://127.0.0.1:4317/x")));
        assert!(!is_app_page(Some(APP), Some("http://127.0.0.1:4318/")));
        assert!(!is_app_page(None, Some(APP)));
        assert!(!is_app_page(Some(APP), None));
    }

    #[test]
    fn external_links_need_an_activated_main_frame_link_to_http_hosts() {
        assert_eq!(
            external_link(Some(APP), &link("https://example.com/a")),
            Some("https://example.com/a")
        );
        assert_eq!(
            external_link(Some(APP), &link("HTTP://example.com")),
            Some("HTTP://example.com")
        );
        for url in [
            "file:///etc/passwd",
            "mailto:a@b.c",
            "javascript:alert(1)",
            "https:///nohost",
            "https://@/x",
            "http://127.0.0.1:4317/#top",
            "ftp://example.com/",
        ] {
            assert_eq!(external_link(Some(APP), &link(url)), None, "{url}");
        }
        let mut action = link("https://example.com/");
        action.link_activated = false;
        assert_eq!(external_link(Some(APP), &action), None);
        let mut action = link("https://example.com/");
        action.source_is_main_frame = false;
        assert_eq!(external_link(Some(APP), &action), None);
        let mut action = link("https://example.com/");
        action.source_url = Some("https://example.com/");
        assert_eq!(external_link(Some(APP), &action), None);
        assert_eq!(external_link(None, &link("https://example.com/")), None);
    }

    #[test]
    fn navigation_decisions_follow_the_target_frame() {
        let external = link("https://example.com/");
        assert_eq!(
            decide_navigation(Some(APP), Target::MainFrame, Some(APP), &link(APP)),
            Decision::Allow
        );
        assert_eq!(
            decide_navigation(
                Some(APP),
                Target::MainFrame,
                Some("https://example.com/"),
                &external
            ),
            Decision::CancelAndOpen("https://example.com/".into())
        );
        assert_eq!(
            decide_navigation(
                Some(APP),
                Target::MainFrame,
                Some("file:///x"),
                &link("file:///x")
            ),
            Decision::Cancel
        );
        assert_eq!(
            decide_navigation(
                Some(APP),
                Target::OtherFrame,
                Some("https://example.com/"),
                &external
            ),
            Decision::Cancel
        );
        assert_eq!(
            decide_navigation(
                Some(APP),
                Target::NewWindow,
                Some("https://example.com/"),
                &external
            ),
            Decision::Allow
        );
        assert_eq!(
            decide_navigation(Some(APP), Target::NewWindow, Some(APP), &link(APP)),
            Decision::Cancel
        );
    }

    #[test]
    fn responses_must_be_the_app_html_page() {
        assert!(response_allowed(
            true,
            Some(APP),
            Some(APP),
            Some(200),
            Some("text/html")
        ));
        assert!(!response_allowed(
            false,
            Some(APP),
            Some(APP),
            Some(200),
            Some("text/html")
        ));
        assert!(!response_allowed(
            true,
            Some(APP),
            Some(APP),
            Some(404),
            Some("text/html")
        ));
        assert!(!response_allowed(
            true,
            Some(APP),
            Some(APP),
            Some(200),
            Some("text/plain")
        ));
        assert!(!response_allowed(
            true,
            Some(APP),
            Some("http://127.0.0.1:1/"),
            Some(200),
            Some("text/html")
        ));
        assert!(!response_allowed(
            true,
            Some(APP),
            Some(APP),
            None,
            Some("text/html")
        ));
    }
}
