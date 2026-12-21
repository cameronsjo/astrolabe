use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::time::{Duration, Instant};

pub const NONCE_TTL: Duration = Duration::from_secs(60);
pub const COOKIE_TTL: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PaneScope {
    Session,
    Doc,
}

impl PaneScope {
    pub fn cookie_path(self) -> &'static str {
        match self {
            PaneScope::Session => "/session/",
            PaneScope::Doc => "/doc/",
        }
    }

    pub fn cookie_name(self) -> &'static str {
        match self {
            PaneScope::Session => "astrolabe_session",
            PaneScope::Doc => "astrolabe_doc",
        }
    }
}

#[derive(Debug, Clone)]
struct PendingNonce {
    scope: PaneScope,
    target: String,
    created_at: Instant,
}

#[derive(Debug, Clone)]
struct ActiveCookie {
    scope: PaneScope,
    /// What the nonce was minted for: the session id for a session cookie, which then opens
    /// only that session's page and WebSocket.
    target: String,
    created_at: Instant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RedeemedPane {
    pub scope: PaneScope,
    pub target: String,
    pub cookie_token: String,
    pub set_cookie_header: String,
}

#[derive(Debug, Default)]
pub struct PaneAuthStore {
    nonces: HashMap<String, PendingNonce>,
    cookies: HashMap<String, ActiveCookie>,
}

fn random_hex_256() -> std::io::Result<String> {
    let mut buf = [0u8; 32];
    let mut f = File::open("/dev/urandom")?;
    f.read_exact(&mut buf)?;
    let mut out = String::with_capacity(64);
    for b in buf {
        out.push_str(&format!("{b:02x}"));
    }
    Ok(out)
}

impl PaneAuthStore {
    pub fn mint_nonce(
        &mut self,
        scope: PaneScope,
        target: String,
        now: Instant,
    ) -> std::io::Result<String> {
        self.prune(now);
        // A session cookie is bound to its session id and carries it in its `Path`, so the id
        // must be one a session can have (it also keeps the Set-Cookie header well formed).
        if scope == PaneScope::Session && !crate::relay::is_valid_session_id(&target) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "not a session id",
            ));
        }
        let nonce = random_hex_256()?;
        self.nonces.insert(
            nonce.clone(),
            PendingNonce {
                scope,
                target,
                created_at: now,
            },
        );
        Ok(nonce)
    }

    /// Single-use redemption: deletes the nonce immediately and returns a path-scoped
    /// `HttpOnly; SameSite=Strict` cookie (never authorizing operator approvals).
    pub fn redeem_nonce(&mut self, nonce: &str, now: Instant) -> Option<RedeemedPane> {
        self.prune(now);
        let entry = self.nonces.remove(nonce)?;
        if now.saturating_duration_since(entry.created_at) >= NONCE_TTL {
            return None;
        }
        let token = random_hex_256().ok()?;
        self.cookies.insert(
            token.clone(),
            ActiveCookie {
                scope: entry.scope,
                target: entry.target.clone(),
                created_at: now,
            },
        );
        // A session cookie is sent only to its own session's page and WebSocket, so opening a
        // second session does not replace the first one's cookie.
        let path = match entry.scope {
            PaneScope::Session => format!("{}{}", entry.scope.cookie_path(), entry.target),
            PaneScope::Doc => entry.scope.cookie_path().to_string(),
        };
        let set_cookie_header = format!(
            "{}={}; Path={}; HttpOnly; SameSite=Strict; Max-Age={}",
            entry.scope.cookie_name(),
            token,
            path,
            COOKIE_TTL.as_secs()
        );
        Some(RedeemedPane {
            scope: entry.scope,
            target: entry.target,
            cookie_token: token,
            set_cookie_header,
        })
    }

    /// Whether `token` is a live cookie of `required_scope`. With `target`, the cookie must
    /// also have been issued for that target (a session cookie for that session id).
    pub fn verify_cookie(
        &self,
        token: &str,
        required_scope: PaneScope,
        target: Option<&str>,
        now: Instant,
    ) -> bool {
        let Some(entry) = self.cookies.get(token) else {
            return false;
        };
        entry.scope == required_scope
            && target.is_none_or(|t| entry.target == t)
            && now.saturating_duration_since(entry.created_at) < COOKIE_TTL
    }

    pub fn prune(&mut self, now: Instant) {
        self.nonces
            .retain(|_, n| now.saturating_duration_since(n.created_at) < NONCE_TTL);
        self.cookies
            .retain(|_, c| now.saturating_duration_since(c.created_at) < COOKIE_TTL);
    }
}

/// Strictly validates `Host` against `127.0.0.1:<port>` (rejects `localhost` and DNS rebinding).
pub fn validate_host(host: Option<&str>, port: u16) -> bool {
    host == Some(format!("127.0.0.1:{port}").as_str())
}

/// Strictly validates `Origin` against `http://127.0.0.1:<port>` (required on all cookie auth).
pub fn validate_origin(origin: Option<&str>, port: u16) -> bool {
    origin == Some(format!("http://127.0.0.1:{port}").as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_single_use_nonce_ttl_and_cookie_scope_isolation() {
        let mut store = PaneAuthStore::default();
        let t0 = Instant::now();
        let nonce = store.mint_nonce(PaneScope::Session, "ses_1".into(), t0).unwrap();

        let redeemed = store.redeem_nonce(&nonce, t0 + Duration::from_secs(5)).unwrap();
        assert_eq!(redeemed.scope, PaneScope::Session);
        assert!(redeemed.set_cookie_header.contains("Path=/session/ses_1;"));
        assert!(redeemed.set_cookie_header.contains("HttpOnly; SameSite=Strict"));

        // Second redemption of the same nonce MUST fail.
        assert!(store.redeem_nonce(&nonce, t0 + Duration::from_secs(6)).is_none());

        // Session cookie MUST NOT validate against Doc scope.
        let t = t0 + Duration::from_secs(10);
        assert!(store.verify_cookie(&redeemed.cookie_token, PaneScope::Session, Some("ses_1"), t));
        assert!(!store.verify_cookie(&redeemed.cookie_token, PaneScope::Doc, None, t));
        // A session cookie MUST NOT open another session.
        assert!(!store.verify_cookie(&redeemed.cookie_token, PaneScope::Session, Some("ses_2"), t));

        // Expired nonce MUST fail.
        let n2 = store.mint_nonce(PaneScope::Doc, "/vault/a.md".into(), t0).unwrap();
        assert!(store.redeem_nonce(&n2, t0 + Duration::from_secs(61)).is_none());
    }

    #[test]
    fn a_session_nonce_needs_a_session_id_target() {
        let mut store = PaneAuthStore::default();
        let t0 = Instant::now();
        for bad in ["", "a/b", "x; Path=/", "unattributed", &"a".repeat(65)] {
            assert!(
                store.mint_nonce(PaneScope::Session, bad.into(), t0).is_err(),
                "{bad:?}"
            );
        }
        // Doc targets are paths and keep working.
        assert!(store.mint_nonce(PaneScope::Doc, "/vault/a.md".into(), t0).is_ok());
    }

    #[test]
    fn strictly_enforces_loopback_host_and_origin() {
        assert!(validate_host(Some("127.0.0.1:48110"), 48110));
        assert!(!validate_host(Some("localhost:48110"), 48110));
        assert!(!validate_host(Some("evil.example:48110"), 48110));
        assert!(!validate_host(None, 48110));

        assert!(validate_origin(Some("http://127.0.0.1:48110"), 48110));
        assert!(!validate_origin(Some("http://localhost:48110"), 48110));
        assert!(!validate_origin(None, 48110));
    }
}
