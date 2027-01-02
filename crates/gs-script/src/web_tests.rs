use super::*;

const OPEN: &str = "0123456789abcdef0123456789abcdef";
const LOCAL: (std::net::Ipv4Addr, u16) = (std::net::Ipv4Addr::LOCALHOST, 0);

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
    lock(&web.pages).open.insert(OPEN.to_string(), page);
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
    let send = || {
        let post = post.clone();
        std::thread::spawn(move || ask(at, post.as_bytes()))
    };
    let take = || loop {
        if let Some(post) = lock(&web.pages).posts.pop_front() {
            return post;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    for (ok, status) in [(true, "303"), (false, "500")] {
        let browser = send();
        let taken = take();
        assert_eq!(taken.form, [("class".to_string(), "med".to_string())]);
        taken.done.send(ok).expect("who waits");
        let got = browser.join().expect("a browser");
        assert!(got.starts_with(&format!("HTTP/1.1 {status} ")), "{got}");
        let again = got.contains(&format!("\r\nLocation: {OPEN}\r\n"));
        assert_eq!(again, ok, "{got}");
    }
    // One is taken and never ends: it may have done its work. The others are not taken, and
    // one page has only so many of them.
    let browser = send();
    let taken = take();
    let start = Instant::now();
    let others: Vec<_> = (0..=MAX_WAITING).map(|_| send()).collect();
    let mut got: Vec<_> = (others.into_iter())
        .map(|b| b.join().expect("a browser")[9..12].to_string())
        .collect();
    got.sort();
    assert_eq!(got, ["429", "503", "503", "503", "503"]);
    assert!(start.elapsed() >= ANSWER_LIMIT - Duration::from_millis(100));
    assert!(lock(&web.pages).posts.is_empty());
    let got = browser.join().expect("a browser");
    assert!(got.starts_with("HTTP/1.1 303 "), "{got}");
    drop(taken);
}

#[test]
fn a_slow_connection_ends() {
    let (_web, at) = server(page("x", false));
    let mut stream = TcpStream::connect(at).expect("a connection");
    (stream.set_read_timeout(Some(Duration::from_millis(200)))).expect("a timeout");
    let start = Instant::now();
    // It drips, and is never silent for long.
    loop {
        let _ = stream.write_all(b"G");
        let waits = [std::io::ErrorKind::WouldBlock, std::io::ErrorKind::TimedOut];
        match stream.read(&mut [0]) {
            Err(e) if waits.contains(&e.kind()) => {}
            Ok(1) => panic!("it is answered"),
            _ => break,
        }
        assert!(start.elapsed() < READ_LIMIT * 2, "it stays");
    }
    assert!(start.elapsed() >= READ_LIMIT / 2);
}

#[test]
fn many_connections_are_held_off() {
    let (_web, at) = server(page("x", false));
    let idle: Vec<_> = (0..MAX_CONNECTIONS)
        .map(|_| TcpStream::connect(at).expect("a connection"))
        .collect();
    std::thread::sleep(Duration::from_millis(300));
    let get = format!("GET /{OPEN} HTTP/1.1\r\n\r\n");
    assert_eq!(ask(at, get.as_bytes()), "", "one too many is answered");
    drop(idle);
    std::thread::sleep(Duration::from_millis(300));
    assert!(ask(at, get.as_bytes()).starts_with("HTTP/1.1 200 "));
}

#[test]
fn one_address_gets_a_part_of_the_places() {
    let ip = |text: &str| text.parse::<IpAddr>().expect("an address");
    let now = Instant::now();
    for (one, same, other) in [
        ("192.0.2.1", "::ffff:192.0.2.1", "192.0.2.2"),
        ("2001:db8:0:1::1", "2001:db8:0:ff::2", "2001:db8:0:100::1"),
    ] {
        let mut gate = Gate::new(now);
        let mut held: Vec<_> = (0..MAX_OF_ONE).map(|_| gate.enter(ip(one), now)).collect();
        assert!(held.iter().all(Option::is_some));
        assert!(gate.enter(ip(same), now).is_none());
        assert!(gate.enter(ip(other), now).is_some());
        held.pop();
        assert!(gate.enter(ip(same), now).is_some());
    }
    // Quick ones count too, and only against whom they come from.
    let mut gate = Gate::new(now);
    let mut came = |from: &str, at| {
        (0..1000)
            .filter(|_| gate.enter(ip(from), at).is_some())
            .count()
    };
    assert_eq!(came("192.0.2.1", now), MAX_A_SECOND as usize);
    assert_eq!(came("192.0.2.2", now), MAX_A_SECOND as usize);
    assert_eq!(came("::1", now), 1000);
    assert_eq!(came("192.0.2.1", now + Duration::from_secs(1)), 30);
}

#[test]
fn a_page_needs_room() {
    let mut pages = Pages::default();
    let (big, one) = ([b'x'; MAX_PAGE], &b"x"[..]);
    assert!(pages.fits((1, 1, 1), &big).is_ok());
    assert!(pages.fits((1, 1, 1), &[b'x'; MAX_PAGE + 1]).is_err());
    let mut add = |serial, player, html: &[u8]| {
        let mut page = page("", false);
        (page.serial, page.player, page.html) = (serial, player, html.into());
        pages.open.insert(format!("{serial} {player}"), page);
    };
    (1..=MAX_PAGES as u16).for_each(|player| add(1, player, one));
    let most = (MAX_OWN_BYTES / MAX_PAGE) as u16;
    (1..=most).for_each(|player| add(2, player, &big));
    // In place of a page of its own there is room.
    assert!(pages.fits((1, 1, 999), one).is_err() && pages.fits((1, 1, 1), one).is_ok());
    assert!(pages.fits((2, 1, 999), one).is_err() && pages.fits((2, 1, 1), &big).is_ok());
    assert!(pages.fits((3, 1, 1), &big).is_ok());
}

#[test]
fn a_change_of_the_settings_moves_the_server_or_ends_it() {
    let (web, at) = server(page("x", false));
    let doc = |text: &str| Some(crate::cfg::parse(text).expect("toml"));
    let get = format!("GET /{OPEN} HTTP/1.1\r\n\r\n");
    let free = TcpListener::bind(LOCAL).and_then(|l| l.local_addr());
    let free = free.expect("a free port");
    web.changed(doc(&format!("listen = \"{free}\"")))
        .expect("moved");
    assert!(TcpStream::connect(at).is_err(), "it still listens");
    assert!(ask(free, get.as_bytes()).starts_with("HTTP/1.1 200 "));
    web.changed(None).expect("stopped");
    assert!(TcpStream::connect(free).is_err(), "it still listens");
    assert!(lock(&web.pages).open.is_empty());
    // Nothing starts before a page is shown.
    web.changed(doc(&format!("listen = \"{free}\"")))
        .expect("nothing to do");
    assert!(TcpStream::connect(free).is_err());
}

#[test]
fn names_of_pages_are_all_different() {
    let some: std::collections::HashSet<_> = (0..1000).map(|_| token().expect("bits")).collect();
    assert_eq!(some.len(), 1000);
    assert!(some.iter().all(|t| t.len() == 32));
}
