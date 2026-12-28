//! FORK(proxy): the macOS system proxy for the updater's curl calls.
//!
//! `/usr/bin/curl` reads proxy environment variables but not the system proxy
//! settings (System Settings > Network > Proxies), so on a network that only
//! routes out through a proxy the update check fails: the release host does
//! not resolve, or the proxy answers 407. `curl_args` resolves the proxy the
//! system would use for a URL and returns the flags that send curl through it,
//! authenticating with the login's Kerberos ticket (`--proxy-negotiate -U :`).
//! With no proxy for the URL it returns nothing, so curl behaves as before.
//!
//! Order: proxy environment variables set (curl uses them; nothing added),
//! then a PAC file (`ProxyAutoConfigURLString`, evaluated by CFNetwork, as
//! Safari does), then the static HTTPS proxy and its exception list, which
//! is also the fallback when the PAC will not load, answer in 10 seconds, or
//! evaluate. Auto-discovery (WPAD) is not resolved.

/// The proxy settings `scutil --proxy` prints that the updater uses.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct SystemProxy {
    pub pac: Option<String>,
    /// The Web Proxy (HTTP), for `http://` URLs.
    pub http: Option<(String, u16)>,
    /// The Secure Web Proxy (HTTPS), for `https://` URLs.
    pub https: Option<(String, u16)>,
    pub exceptions: Vec<String>,
    pub exclude_simple: bool,
}

/// How a URL is reached.
#[derive(Debug, PartialEq, Eq)]
pub enum Route {
    Direct,
    /// Through `host:port`.
    Proxy(String),
    /// Ask the PAC file at this URL.
    Pac(String),
}

/// Reads `scutil --proxy` output. Keys it does not use are skipped; a key
/// that is switched off (`HTTPSEnable : 0`) leaves its proxy unset.
pub fn parse_scutil(text: &str) -> SystemProxy {
    let mut keys = std::collections::HashMap::new();
    let mut exceptions = Vec::new();
    let mut in_exceptions = false;
    for line in text.lines().map(str::trim) {
        if in_exceptions {
            if line == "}" {
                in_exceptions = false;
            } else if let Some((_, value)) = line.split_once(" : ") {
                exceptions.push(value.trim().to_owned());
            }
            continue;
        }
        let Some((key, value)) = line.split_once(" : ") else {
            continue;
        };
        if key == "ExceptionsList" {
            in_exceptions = value.trim() == "<array> {";
            continue;
        }
        keys.insert(key.to_owned(), value.trim().to_owned());
    }
    let on = |k: &str| keys.get(k).map(String::as_str) == Some("1");
    let pac = on("ProxyAutoConfigEnable")
        .then(|| keys.get("ProxyAutoConfigURLString").cloned())
        .flatten()
        .filter(|u| !u.is_empty());
    // `prefix` is HTTP or HTTPS: <prefix>Enable, <prefix>Proxy, <prefix>Port.
    let proxy_of = |prefix: &str, default_port: u16| {
        on(&format!("{prefix}Enable"))
            .then(|| {
                let host = keys.get(&format!("{prefix}Proxy"))?;
                let port = keys
                    .get(&format!("{prefix}Port"))
                    .map_or(Some(default_port), |p| p.parse().ok())?;
                valid_endpoint(host, port).then(|| (host.clone(), port))
            })
            .flatten()
    };
    SystemProxy {
        pac,
        http: proxy_of("HTTP", 80),
        https: proxy_of("HTTPS", 443),
        exceptions,
        exclude_simple: on("ExcludeSimpleHostnames"),
    }
}

/// The host of an `http(s)://` URL, lowercased, without port or brackets.
pub fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let authority = rest.split(['/', '?', '#']).next()?;
    let authority = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let host = if let Some(v6) = authority.strip_prefix('[') {
        v6.split(']').next()?
    } else {
        authority.split(':').next()?
    };
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

/// Whether `host` matches one entry of the exception list: an exact name, a
/// `*` wildcard (`*.local`), a leading-dot suffix (`.corp.example`), or an
/// IPv4 prefix (`169.254/16`, `10.0.0.0/8`). A plain name matches only
/// itself, and IPv6 prefixes match nothing.
// debt: an approximation of CFNetwork's bypass matching; follow it exactly when a bypass entry is reported not honoured.
pub fn excepted(host: &str, entry: &str) -> bool {
    let entry = entry.trim().to_ascii_lowercase();
    if let Some((net, bits)) = entry.split_once('/') {
        return ipv4_in(host, net, bits);
    }
    if let Some(suffix) = entry.strip_prefix('.') {
        return host == suffix || host.ends_with(&entry);
    }
    if entry.contains('*') {
        glob(&entry, host)
    } else {
        entry == host
    }
}

fn glob(pattern: &str, text: &str) -> bool {
    match pattern.split_once('*') {
        None => pattern == text,
        Some((head, tail)) => {
            let Some(rest) = text.strip_prefix(head) else {
                return false;
            };
            (0..=rest.len())
                .filter(|&i| rest.is_char_boundary(i))
                .any(|i| glob(tail, &rest[i..]))
        }
    }
}

fn ipv4_in(host: &str, net: &str, bits: &str) -> bool {
    let Ok(addr) = host.parse::<std::net::Ipv4Addr>() else {
        return false;
    };
    let Ok(bits) = bits.parse::<u32>() else {
        return false;
    };
    if bits > 32 {
        return false;
    }
    // scutil writes short forms: `169.254/16` is 169.254.0.0/16.
    let mut octets = [0u8; 4];
    for (i, part) in net.split('.').enumerate() {
        let (Some(slot), Ok(v)) = (octets.get_mut(i), part.parse::<u8>()) else {
            return false;
        };
        *slot = v;
    }
    let mask = if bits == 0 {
        0
    } else {
        u32::MAX << (32 - bits)
    };
    u32::from(addr) & mask == u32::from(std::net::Ipv4Addr::from(octets)) & mask
}

/// `localhost` (and `*.localhost`, with or without a trailing dot), 127.0.0.0/8 and `::1`: never proxied.
pub fn is_loopback(host: &str) -> bool {
    let host = host.strip_suffix('.').unwrap_or(host);
    host == "localhost"
        || host.ends_with(".localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

/// Where the system sends a request for `host`: loopback always direct, then
/// the PAC, then the proxy for the URL's scheme (`https` picks the Secure Web
/// Proxy, otherwise the Web Proxy; no proxy for that scheme is direct) and
/// the exception list.
pub fn route(proxy: &SystemProxy, host: &str, https: bool) -> Route {
    if is_loopback(host) {
        return Route::Direct;
    }
    if let Some(pac) = &proxy.pac {
        return Route::Pac(pac.clone());
    }
    let for_scheme = if https { &proxy.https } else { &proxy.http };
    let Some((p_host, port)) = for_scheme else {
        return Route::Direct;
    };
    let simple = !host.contains('.') && !host.contains(':');
    if (proxy.exclude_simple && simple) || proxy.exceptions.iter().any(|e| excepted(host, e)) {
        return Route::Direct;
    }
    Route::Proxy(endpoint(p_host, *port))
}

/// The first usable answer of a PAC evaluation (CFNetwork's proxy list as
/// JSON): `Some(host:port)` for an HTTP or HTTPS proxy, `None` for DIRECT.
/// Kinds curl is not given here (SOCKS) are skipped, as a browser falls
/// through a PAC list; a list with nothing usable is DIRECT.
pub fn pac_choice(json: &str) -> Option<String> {
    let list: Vec<serde_json::Value> = serde_json::from_str(json).ok()?;
    for entry in list {
        match entry["kCFProxyTypeKey"].as_str() {
            Some("kCFProxyTypeNone") => return None,
            Some("kCFProxyTypeHTTP" | "kCFProxyTypeHTTPS") => {
                let host = entry["kCFProxyHostNameKey"].as_str().unwrap_or_default();
                let port = entry["kCFProxyPortNumberKey"]
                    .as_u64()
                    .and_then(|p| u16::try_from(p).ok())
                    .unwrap_or(0);
                if valid_endpoint(host, port) {
                    return Some(endpoint(host, port));
                }
            }
            _ => {}
        }
    }
    None
}

/// A host name or IP literal and a non-zero port: what goes into `-x`.
fn valid_endpoint(host: &str, port: u16) -> bool {
    port != 0
        && !host.is_empty()
        && host.len() <= 253
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':'))
}

fn endpoint(host: &str, port: u16) -> String {
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

/// `url` with everything between `://` and the last `@` dropped, for logs
/// (fail-closed even when a password contains an unencoded `/`, `?`, or `#`).
pub fn without_userinfo(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_owned();
    };
    match rest.rfind('@') {
        Some(at) => format!("{scheme}://{}", &rest[at + 1..]),
        None => url.to_owned(),
    }
}

/// Whether `url` starts with one of `schemes`, ignoring case.
pub fn has_scheme(url: &str, schemes: &[&str]) -> bool {
    schemes.iter().any(|s| {
        url.get(..s.len())
            .is_some_and(|p| p.eq_ignore_ascii_case(s))
    })
}

/// curl's flags for a proxy that may ask for Negotiate (Kerberos/SPNEGO)
/// authentication; `-U :` takes the identity from the login's ticket.
pub fn proxy_flags(endpoint: &str) -> Vec<String> {
    vec![
        "-x".into(),
        format!("http://{endpoint}"),
        "--proxy-negotiate".into(),
        "-U".into(),
        ":".into(),
    ]
}

/// Whether the environment already gives curl a proxy for `url`.
pub fn env_has_proxy(url: &str, get: impl Fn(&str) -> Option<String>) -> bool {
    let https = url.starts_with("https://");
    // curl reads only the lowercase http_proxy (CGI's HTTP_PROXY is a header).
    let names: &[&str] = if https {
        &["https_proxy", "HTTPS_PROXY", "all_proxy", "ALL_PROXY"]
    } else {
        &["http_proxy", "all_proxy", "ALL_PROXY"]
    };
    names.iter().any(|n| get(n).is_some_and(|v| !v.is_empty()))
}

/// The proxy flags for one curl call to `url`: empty for a direct request.
/// Any failure (no scutil, a PAC that will not load) is logged and leaves
/// the request direct, as it was before this module.
#[cfg(target_os = "macos")]
pub fn curl_args(url: &str) -> Vec<String> {
    if env_has_proxy(url, |n| std::env::var(n).ok()) {
        return Vec::new();
    }
    let Some(host) = host_of(url) else {
        return Vec::new();
    };
    let scutil = match std::process::Command::new("/usr/sbin/scutil")
        .arg("--proxy")
        .stdin(std::process::Stdio::null())
        .output()
    {
        Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout).into_owned(),
        Ok(out) => {
            tracing::warn!(
                "Reading the system proxy failed; requesting directly. scutil: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            );
            return Vec::new();
        }
        Err(e) => {
            tracing::warn!("Reading the system proxy failed; requesting directly. scutil: {e}");
            return Vec::new();
        }
    };
    let system = parse_scutil(&scutil);
    let https = has_scheme(url, &["https://"]);
    let chosen = match route(&system, &host, https) {
        Route::Direct => None,
        Route::Proxy(p) => Some(p),
        Route::Pac(pac_url) => {
            match pac_text(&pac_url).and_then(|script| pac_eval(&script, url, PAC_TIMEOUT)) {
                Ok(choice) => choice,
                Err(e) => {
                    // The static proxy, when one is set too; else direct.
                    let fallback = match route(
                        &SystemProxy {
                            pac: None,
                            ..system
                        },
                        &host,
                        https,
                    ) {
                        Route::Proxy(p) => Some(p),
                        _ => None,
                    };
                    tracing::warn!(
                        "Evaluating the proxy auto-config failed; using the static proxy or a direct request. PAC: {}, Error: {e}, Fallback: {}",
                        without_userinfo(&pac_url),
                        fallback.as_deref().unwrap_or("direct")
                    );
                    fallback
                }
            }
        }
    };
    chosen.map(|p| proxy_flags(&p)).unwrap_or_default()
}

#[cfg(not(target_os = "macos"))]
pub fn curl_args(_url: &str) -> Vec<String> {
    Vec::new()
}

/// A PAC file larger than this is not evaluated (it goes in through the
/// environment, which shares the argument size limit).
#[cfg(target_os = "macos")]
const PAC_MAX: usize = 512 * 1024;

/// How long a PAC evaluation may take.
#[cfg(target_os = "macos")]
const PAC_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// The PAC file, fetched directly: it is how the proxy is found, so it is
/// normally served from inside the network.
#[cfg(target_os = "macos")]
fn pac_text(pac_url: &str) -> Result<String, String> {
    // It comes from system settings; still, a value starting with `-` would be a curl option.
    if !has_scheme(pac_url, &["http://", "https://", "file://"]) {
        return Err(format!(
            "not an http, https or file URL: {}",
            without_userinfo(pac_url)
        ));
    }
    let out = crate::spawn::command(crate::update::system("curl"))
        .args([
            "-fsSL",
            "--noproxy",
            "*",
            "--max-time",
            "10",
            "--max-filesize",
            &PAC_MAX.to_string(),
            pac_url,
        ])
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("curl: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "curl: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    String::from_utf8(out.stdout).map_err(|e| format!("not UTF-8: {e}"))
}

/// CFNetwork evaluates the script for the URL (the same evaluator the system
/// uses, with the PAC helper functions), called through JavaScript for
/// Automation so the app needs no CFNetwork binding.
#[cfg(target_os = "macos")]
const PAC_EVAL: &str = "ObjC.import('Foundation'); ObjC.import('CoreServices');
function run(argv) {
  const script = $.NSProcessInfo.processInfo.environment.objectForKey('ASTROLABE_PAC_SCRIPT');
  const res = $.CFNetworkCopyProxiesForAutoConfigurationScript(script, $.NSURL.URLWithString(argv[0]), null);
  return JSON.stringify(ObjC.deepUnwrap(ObjC.castRefToObject(res)) || null);
}";

/// `Ok(Some(host:port))` to use a proxy, `Ok(None)` for DIRECT.
///
/// The script goes in through the environment, never as an argument:
/// osascript reads arguments as options until the first one that does not
/// start with `-`, so a PAC body starting with `-e` would run as JXA. The
/// one argument is the URL, which must start with its scheme.
/// A PAC script that loops or hangs on a lookup is killed after `timeout`,
/// so it cannot stall the update checker's thread.
#[cfg(target_os = "macos")]
pub fn pac_eval(
    script: &str,
    url: &str,
    timeout: std::time::Duration,
) -> Result<Option<String>, String> {
    use std::process::Stdio;
    if !has_scheme(url, &["http://", "https://"]) {
        return Err(format!("not an http or https URL: {url}"));
    }
    let mut child = std::process::Command::new("/usr/bin/osascript")
        .args(["-l", "JavaScript", "-e", PAC_EVAL, url])
        .env("ASTROLABE_PAC_SCRIPT", script)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("osascript: {e}"))?;
    let deadline = std::time::Instant::now() + timeout;
    // debt: polls every 50 ms (one PAC evaluation per update request); a pipe-driven wait if it ever runs often.
    while child
        .try_wait()
        .map_err(|e| format!("osascript: {e}"))?
        .is_none()
    {
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "the PAC script did not answer within {}s",
                timeout.as_secs()
            ));
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("osascript: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout);
    if !out.status.success() || text.trim() == "null" {
        return Err(format!(
            "the PAC script gave no answer: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(pac_choice(text.trim()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAC: &str = include_str!("fixtures/scutil-pac.txt");
    const STATIC: &str = include_str!("fixtures/scutil-static.txt");
    const DIRECT: &str = include_str!("fixtures/scutil-direct.txt");
    const PAC_RESULT: &str = include_str!("fixtures/pac-result.json");
    #[cfg(target_os = "macos")]
    const T: std::time::Duration = std::time::Duration::from_secs(20);

    #[test]
    fn scutil_output_parses_into_pac_static_and_none() {
        let pac = parse_scutil(PAC);
        assert_eq!(pac.pac.as_deref(), Some("http://pac.example/proxy.pac"));
        assert_eq!(pac.https, None);
        let fixed = parse_scutil(STATIC);
        assert_eq!(fixed.pac, None);
        assert_eq!(fixed.https, Some(("proxy.example".into(), 8080)));
        assert_eq!(fixed.http, Some(("web-proxy.example".into(), 3128)));
        assert_eq!(
            fixed.exceptions,
            [
                "*.local",
                "169.254/16",
                "intranet.example",
                "*.corp.example",
                "10.0/8"
            ]
        );
        assert!(fixed.exclude_simple);
        assert_eq!(
            parse_scutil(DIRECT),
            SystemProxy {
                exceptions: vec!["*.local".into(), "169.254/16".into()],
                ..Default::default()
            }
        );
    }

    #[test]
    fn a_proxy_switched_off_or_malformed_is_not_used() {
        let off = STATIC
            .replace("HTTPSEnable : 1", "HTTPSEnable : 0")
            .replace("ProxyAutoConfigEnable : 1", "");
        assert_eq!(parse_scutil(&off).https, None);
        let bad_port = STATIC.replace("HTTPSPort : 8080", "HTTPSPort : 99999");
        assert_eq!(parse_scutil(&bad_port).https, None);
        let bad_host = STATIC.replace(
            "HTTPSProxy : proxy.example",
            "HTTPSProxy : proxy.example;rm",
        );
        assert_eq!(parse_scutil(&bad_host).https, None);
        let pac_off = PAC.replace("ProxyAutoConfigEnable : 1", "ProxyAutoConfigEnable : 0");
        assert_eq!(parse_scutil(&pac_off).pac, None);
    }

    #[test]
    fn static_proxy_routes_the_release_host_and_honours_exceptions() {
        let p = parse_scutil(STATIC);
        assert_eq!(
            route(&p, "releases.example.dev", true),
            Route::Proxy("proxy.example:8080".into())
        );
        for host in [
            "printer.local",
            "intranet.example",
            "build.corp.example",
            "169.254.3.4",
            "10.20.30.40",
            "intranet",
        ] {
            assert_eq!(route(&p, host, true), Route::Direct, "{host}");
        }
        assert_eq!(
            route(&p, "11.0.0.1", true),
            Route::Proxy("proxy.example:8080".into())
        );
        assert_eq!(
            route(&parse_scutil(DIRECT), "releases.example.dev", true),
            Route::Direct
        );
        assert_eq!(
            route(&parse_scutil(PAC), "releases.example.dev", true),
            Route::Pac("http://pac.example/proxy.pac".into())
        );
    }

    #[test]
    fn loopback_is_always_direct_even_under_a_pac() {
        for scutil in [STATIC, PAC] {
            let p = parse_scutil(scutil);
            for host in [
                "localhost",
                "app.localhost",
                "127.0.0.1",
                "127.8.9.10",
                "::1",
            ] {
                assert_eq!(route(&p, host, true), Route::Direct, "{host}");
                assert_eq!(route(&p, host, false), Route::Direct, "{host}");
            }
        }
        assert!(!is_loopback("localhost.example"));
        assert!(!is_loopback("128.0.0.1"));
    }

    #[test]
    fn http_urls_use_the_web_proxy_and_https_urls_the_secure_one() {
        let p = parse_scutil(STATIC);
        assert_eq!(
            route(&p, "releases.example.dev", false),
            Route::Proxy("web-proxy.example:3128".into())
        );
        assert_eq!(
            route(&p, "releases.example.dev", true),
            Route::Proxy("proxy.example:8080".into())
        );
        // Only a Secure Web Proxy set: an http:// URL goes direct.
        let https_only = parse_scutil(&STATIC.replace("HTTPEnable : 1", "HTTPEnable : 0"));
        assert_eq!(https_only.http, None);
        assert_eq!(
            route(&https_only, "releases.example.dev", false),
            Route::Direct
        );
        assert_eq!(
            route(&https_only, "releases.example.dev", true),
            Route::Proxy("proxy.example:8080".into())
        );
    }

    #[test]
    fn logged_urls_lose_their_userinfo() {
        assert_eq!(
            without_userinfo("http://user:secret@pac.example/proxy.pac"),
            "http://pac.example/proxy.pac"
        );
        assert_eq!(
            without_userinfo("http://user:p/a?s#s@pac.example/proxy.pac"),
            "http://pac.example/proxy.pac"
        );
        assert_eq!(
            without_userinfo("http://pac.example/a@b.pac"),
            "http://b.pac"
        );
        assert_eq!(
            without_userinfo("file:///Library/proxy.pac"),
            "file:///Library/proxy.pac"
        );
        assert_eq!(without_userinfo("no-scheme"), "no-scheme");
    }

    #[test]
    fn trailing_dot_localhost_is_loopback() {
        assert!(is_loopback("localhost"));
        assert!(is_loopback("localhost."));
        assert!(is_loopback("app.localhost."));
        assert!(!is_loopback("example.com."));
    }

    #[test]
    fn pac_answers_pick_the_first_http_proxy_or_direct() {
        assert_eq!(
            pac_choice(PAC_RESULT).as_deref(),
            Some("proxy.example:8080")
        );
        assert_eq!(
            pac_choice(
                r#"[{"kCFProxyTypeKey":"kCFProxyTypeNone"},{"kCFProxyTypeKey":"kCFProxyTypeHTTP","kCFProxyHostNameKey":"proxy.example","kCFProxyPortNumberKey":8080}]"#
            ),
            None
        );
        assert_eq!(
            pac_choice(
                r#"[{"kCFProxyTypeKey":"kCFProxyTypeSOCKS","kCFProxyHostNameKey":"socks.example","kCFProxyPortNumberKey":1080}]"#
            ),
            None
        );
        assert_eq!(
            pac_choice(
                r#"[{"kCFProxyTypeKey":"kCFProxyTypeHTTP","kCFProxyHostNameKey":"-o/etc/x","kCFProxyPortNumberKey":8080}]"#
            ),
            None
        );
        assert_eq!(pac_choice("not json"), None);
    }

    #[test]
    fn flags_send_curl_through_the_proxy_with_negotiate() {
        assert_eq!(
            proxy_flags("proxy.example:8080"),
            [
                "-x",
                "http://proxy.example:8080",
                "--proxy-negotiate",
                "-U",
                ":"
            ]
        );
        assert_eq!(endpoint("fd00::1", 8080), "[fd00::1]:8080");
    }

    #[test]
    fn hosts_come_out_of_urls() {
        assert_eq!(
            host_of("https://Releases.Example.dev/core/latest.json").as_deref(),
            Some("releases.example.dev")
        );
        assert_eq!(
            host_of("https://user@releases.example.dev:8443/x").as_deref(),
            Some("releases.example.dev")
        );
        assert_eq!(host_of("http://[fd00::1]:80/").as_deref(), Some("fd00::1"));
        assert_eq!(host_of("no-scheme"), None);
    }

    #[test]
    fn a_proxy_in_the_environment_wins() {
        let env = |set: &'static [(&'static str, &'static str)]| {
            move |n: &str| {
                set.iter()
                    .find(|(k, _)| *k == n)
                    .map(|(_, v)| (*v).to_owned())
            }
        };
        assert!(env_has_proxy(
            "https://h/",
            env(&[("HTTPS_PROXY", "http://proxy.example:8080")])
        ));
        assert!(env_has_proxy(
            "https://h/",
            env(&[("all_proxy", "http://proxy.example:8080")])
        ));
        assert!(!env_has_proxy("https://h/", env(&[("HTTPS_PROXY", "")])));
        assert!(!env_has_proxy(
            "https://h/",
            env(&[("http_proxy", "http://proxy.example:8080")])
        ));
        assert!(!env_has_proxy(
            "http://h/",
            env(&[("HTTP_PROXY", "http://proxy.example:8080")])
        ));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn cfnetwork_evaluates_a_pac_script() {
        let script = r#"function FindProxyForURL(url, host) { if (dnsDomainIs(host, ".example.dev")) return "PROXY proxy.example:8080; DIRECT"; return "DIRECT"; }"#;
        assert_eq!(
            pac_eval(script, "https://releases.example.dev/core/latest.json", T)
                .unwrap()
                .as_deref(),
            Some("proxy.example:8080")
        );
        assert_eq!(
            pac_eval(script, "https://elsewhere.example.org/", T).unwrap(),
            None
        );
        assert!(
            pac_eval(
                "function FindProxyForURL(",
                "https://releases.example.dev/",
                T
            )
            .is_err()
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_pac_body_is_only_ever_script_text() {
        // osascript would read an argument starting with `-e` as more JXA.
        let marker = std::env::temp_dir().join(format!("herdr-pac-probe-{}", std::process::id()));
        let _ = std::fs::remove_file(&marker);
        let hostile = format!(
            "-econst a = Application.currentApplication(); a.includeStandardAdditions = true; a.doShellScript('touch {}')",
            marker.display()
        );
        let _ = pac_eval(&hostile, "https://releases.example.dev/", T);
        assert!(!marker.exists(), "a PAC body ran as JXA");
        let script = r#"function FindProxyForURL(url, host) { return "DIRECT"; }"#;
        assert!(pac_eval(script, "-ehttps://releases.example.dev/", T).is_err());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_pac_script_that_never_answers_is_cut_off() {
        let looping = "function FindProxyForURL(url, host) { while (true) {} }";
        let start = std::time::Instant::now();
        let got = pac_eval(
            looping,
            "https://releases.example.dev/",
            std::time::Duration::from_secs(1),
        );
        assert!(got.is_err(), "{got:?}");
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "{:?}",
            start.elapsed()
        );
    }

    #[test]
    fn leading_dot_exceptions_cover_the_domain_and_its_subdomains() {
        assert!(excepted("corp.example", ".corp.example"));
        assert!(excepted("build.corp.example", ".corp.example"));
        assert!(!excepted("notcorp.example", ".corp.example"));
        assert!(!excepted("build.corp.example", "corp.example"));
    }

    #[test]
    fn only_urls_with_an_allowed_scheme_pass() {
        assert!(has_scheme("HTTPS://h/", &["https://"]));
        assert!(has_scheme(
            "file:///Library/proxy.pac",
            &["http://", "file://"]
        ));
        assert!(!has_scheme(
            "-o/x http://h/",
            &["http://", "https://", "file://"]
        ));
        assert!(!has_scheme("ht", &["http://"]));
    }
}
