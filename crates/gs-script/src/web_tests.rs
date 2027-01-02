use super::*;

const OPEN: &str = "0123456789abcdef0123456789abcdef";
const LOCAL: (Ipv4Addr, u16) = (Ipv4Addr::LOCALHOST, 0);

fn head(text: &str) -> Result<Head, u16> {
    Head::read(text.as_bytes())
}

#[test]
fn a_request_is_read_or_refused() {
    let get = |target: &str| head(&format!("GET {target} HTTP/1.1\r\nHost: x"));
    for target in [format!("/{OPEN}"), format!("/panels/{OPEN}?a=/b")] {
        let got = get(&target).expect("a page");
        assert_eq!(
            (got.method, got.token.as_str(), got.length),
            (Method::Get, OPEN, 0)
        );
    }
    for target in [
        "/",
        "/favicon.ico",
        "/../x",
        &format!("/{OPEN}0"),
        &OPEN.to_uppercase(),
    ] {
        assert_eq!(get(target), Err(404), "{target}");
    }
    let post = |lines: &str| head(&format!("POST /{OPEN} HTTP/1.1\r\n{lines}"));
    let form = "Content-Type: application/x-www-form-urlencoded; charset=UTF-8";
    let sent = post(&format!("{form}\r\ncontent-length: 7")).map(|h| h.length);
    assert_eq!(sent, Ok(7));
    for (lines, status) in [
        (form.to_string(), 411),
        (format!("{form}\r\nTransfer-Encoding: chunked"), 411),
        (format!("{form}\r\nContent-Length: 16385"), 413),
        (
            format!("{form}\r\nContent-Length: 99999999999999999999999"),
            413,
        ),
        (format!("{form}\r\nContent-Length: +7"), 400),
        (
            format!("{form}\r\nContent-Length: 7\r\nContent-Length: 7"),
            400,
        ),
        ("Content-Length: 7".to_string(), 415),
        ("no colon".to_string(), 400),
    ] {
        assert_eq!(post(&lines).map(|_| ()), Err(status), "{lines}");
    }
    for (text, status) in [
        (format!("PUT /{OPEN} HTTP/1.1"), 405),
        (format!("GET /{OPEN} HTTP/2"), 400),
        (format!("GET /{OPEN}"), 400),
        (format!("GET /{OPEN} HTTP/1.1 x"), 400),
        (format!("GET /{OPEN} HTTP/1.1\r\nContent-Length: 1"), 400),
        (String::new(), 400),
    ] {
        assert_eq!(head(&text).map(|_| ()), Err(status), "{text}");
    }
}

#[test]
fn the_fields_of_a_form() {
    let got = fields(b"a=1+2&%62=%C3%A9%zz%4&c&=x&&d=%00=&a=3").expect("a form");
    let got: Vec<_> = got.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let want = [
        ("a", "1 2"),
        ("b", "é%zz%4"),
        ("c", ""),
        ("", "x"),
        ("d", "="),
        ("a", "3"),
    ];
    assert_eq!(got, want);
    assert_eq!(
        fields(&b"a&".repeat(MAX_FIELDS)).map(|f| f.len()),
        Ok(MAX_FIELDS)
    );
    assert_eq!(fields(&b"a&".repeat(MAX_FIELDS + 1)), Err(413));
    assert_eq!(fields(b"%ff=%"), Ok(vec![("\u{fffd}".into(), "%".into())]));
}

#[test]
fn the_settings_of_the_owner() {
    let read = |text: &str| Settings::read(&crate::cfg::parse(text).expect("toml"));
    assert_eq!(read(""), Ok(None));
    assert_eq!(read("listen = \"\""), Ok(None));
    let url = |text: &str| read(text).map(|s| s.and_then(|s| s.url));
    let both = "listen = \"0.0.0.0:80\"\nurl = ";
    assert_eq!(url("listen = \"192.0.2.1:80\""), Ok(None));
    assert_eq!(
        url(&format!("{both}\"https://a.example/p/\"")),
        Ok(Some("https://a.example/p".into()))
    );
    for bad in [
        "listen = 80".to_string(),
        "listen = \"80\"".to_string(),
        "listen = \"0.0.0.0:80\"".to_string(),
        format!("{both}\"a.example\""),
        format!("{both}\"http://\""),
        format!("{both}\"http://a.example/\\\"><b>\""),
    ] {
        assert!(read(&bad).is_err(), "{bad}");
    }
}

fn page(html: &str, scripts: bool) -> Page {
    let now = Instant::now();
    Page {
        serial: 1,
        id: 1,
        player: 1,
        user: 7,
        html: html.as_bytes().into(),
        scripts,
        until: now + Duration::from_secs(60),
        loads: 0,
        minute: now,
    }
}

/// A server with one page, and where it listens.
fn server(page: Page) -> (Web, SocketAddr) {
    let web = Web::default();
    lock(&web.pages).add(OPEN.to_string(), page);
    let settings = Settings {
        listen: LOCAL.into(),
        url: None,
    };
    let url = web.start(settings).expect("a server");
    let at = url.trim_start_matches("http://").parse();
    (web, at.expect("an address"))
}

fn ask(at: SocketAddr, request: &[u8]) -> String {
    let mut stream = TcpStream::connect(at).expect("a connection");
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .expect("a timeout");
    stream.write_all(request).expect("sent");
    let mut got = Vec::new();
    // The server may cut a request off that it does not read to its end.
    let _ = stream.read_to_end(&mut got);
    String::from_utf8(got).expect("text")
}

#[test]
fn a_page_is_served_until_it_closes() {
    let (web, at) = server(page("<p>héllo", false));
    let get = format!("GET /{OPEN} HTTP/1.1\r\n\r\n");
    let got = ask(at, get.as_bytes());
    assert!(
        got.starts_with("HTTP/1.1 200 OK\r\n") && got.ends_with("\r\n\r\n<p>héllo"),
        "{got}"
    );
    assert!(
        got.contains("Content-Length: 9\r\n") && got.contains("script-src 'none'"),
        "{got}"
    );
    let only = ask(at, get.replace("GET", "HEAD").as_bytes());
    assert!(
        only.contains("Content-Length: 9\r\n") && only.ends_with("\r\n\r\n"),
        "{only}"
    );
    assert!(ask(at, b"nonsense\r\n\r\n").starts_with("HTTP/1.1 400 "));
    assert!(ask(at, &[b'x'; MAX_HEAD + 4096]).starts_with("HTTP/1.1 431 "));

    (lock(&web.pages).open.get_mut(OPEN).expect("the page")).loads = MAX_LOADS;
    assert!(ask(at, get.as_bytes()).starts_with("HTTP/1.1 429 "));
    lock(&web.pages).remove_where(|p| p.player == 1);
    assert!(ask(at, get.as_bytes()).starts_with("HTTP/1.1 404 "));
    assert!(ask(at, get.as_bytes()).ends_with("This page is closed.</p>"));
    web.stop();
    assert!(TcpStream::connect(at).is_err(), "it still listens");
}

#[test]
fn a_form_waits_for_the_plugin() {
    let (web, at) = server(page("x", true));
    let post = format!(
        "POST /{OPEN} HTTP/1.1\r\nContent-Type: application/x-www-form-urlencoded\r\n\
         Content-Length: 9\r\n\r\nclass=med"
    );
    let pages = Arc::clone(&web.pages);
    let plugin = std::thread::spawn(move || loop {
        if let Some(post) = lock(&pages).posts.pop_front() {
            assert_eq!(post.form, [("class".to_string(), "med".to_string())]);
            post.done.send(()).expect("who waits");
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    });
    let got = ask(at, post.as_bytes());
    plugin.join().expect("the plugin");
    assert!(got.starts_with("HTTP/1.1 303 "), "{got}");
    assert!(got.contains(&format!("\r\nLocation: {OPEN}\r\n")), "{got}");
    // Nobody takes this one.
    let start = Instant::now();
    assert!(ask(at, post.as_bytes()).starts_with("HTTP/1.1 503 "));
    assert!(start.elapsed() >= ANSWER_LIMIT);
}

#[test]
fn slow_and_many_connections_are_held_off() {
    let (_web, at) = server(page("x", false));
    let idle: Vec<_> = (0..MAX_CONNECTIONS)
        .map(|_| TcpStream::connect(at).expect("a connection"))
        .collect();
    std::thread::sleep(Duration::from_millis(300));
    let get = format!("GET /{OPEN} HTTP/1.1\r\n\r\n");
    assert_eq!(ask(at, get.as_bytes()), "", "one too many is answered");
    // Each ends by itself, however it drips.
    let start = Instant::now();
    for stream in &idle {
        let _ = (&*stream).write_all(b"G");
    }
    std::thread::sleep(READ_LIMIT);
    for mut stream in idle {
        let left = Duration::from_secs(8).saturating_sub(start.elapsed());
        stream
            .set_read_timeout(Some(left.max(Duration::from_millis(1))))
            .expect("a timeout");
        let mut byte = [0];
        assert!(!matches!(stream.read(&mut byte), Ok(1)));
    }
    assert!(ask(at, get.as_bytes()).starts_with("HTTP/1.1 200 "));
}

#[test]
fn one_address_gets_a_part_of_the_places() {
    let all = Arc::default();
    let other: IpAddr = Ipv4Addr::new(192, 0, 2, 1).into();
    let mut held: Vec<_> = (0..MAX_OF_ONE).map(|_| Place::take(&all, other)).collect();
    assert!(held.iter().all(Option::is_some));
    // The same address, written the other way.
    let mapped = Ipv4Addr::new(192, 0, 2, 1).to_ipv6_mapped().into();
    assert!(Place::take(&all, mapped).is_none());
    assert!(Place::take(&all, Ipv4Addr::new(192, 0, 2, 2).into()).is_some());
    held.pop();
    assert!(Place::take(&all, other).is_some());
}

#[test]
fn the_bytes_of_pages_are_counted() {
    let mut pages = Pages::default();
    assert!(pages.fits(1, MAX_PAGE).is_ok() && pages.fits(1, MAX_PAGE + 1).is_err());
    for i in 0..MAX_PAGES {
        let html = "x".repeat(10);
        pages.add(i.to_string(), page(&html, false));
    }
    assert!(pages.fits(1, 1).is_err() && pages.fits(2, 1).is_ok());
    pages.remove_where(|p| p.serial == 1);
    assert_eq!((pages.bytes, pages.open.len()), (0, 0));
    pages.bytes = MAX_BYTES;
    assert!(pages.fits(2, 1).is_err());
}

#[test]
fn names_of_pages_are_all_different() {
    let some: std::collections::HashSet<_> = (0..1000).map(|_| token().expect("bits")).collect();
    assert_eq!(some.len(), 1000);
    assert!(some.iter().all(|t| t.len() == 32));
}
