//! `astrolabe-ctl phone code | wait | accept | forget`: lets the Astrolabe app on a phone in to this Mac with
//! one scan, in place of a command to paste. `phone asks` is in `asks.rs`.
//!
//! `code` makes a throwaway SSH key, lists it in `~/.ssh/authorized_keys` and prints what the phone
//! scans: the account, the Mac's name on its tailnet, the Mac's own SSH host key and the throwaway
//! key. That key works for five minutes, only from a tailnet address, and sshd runs one command for
//! it whatever the phone asks for: `accept`. `accept` reads the public key the phone made for
//! itself, lists that one and takes the throwaway out. `wait` tells the window how it went, and the
//! code is good only while it runs: close the window and nothing gets in. `forget` takes a phone out.
//!
//! Nothing listens on the network that wasn't already (Remote Login), and the phone signs in the
//! way it will every day after, so a scan that works proves the whole path. The phone knows the Mac
//! by the host key in the code, so it has no fingerprint to ask about.

use serde_json::{Value, json};
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, BufRead, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const USAGE: &str = "usage: astrolabe-ctl phone code | wait <id> | forget <key>\n(sshd runs `phone accept <id>` when the phone answers, and the phone runs `phone asks`)";

/// How long a code is good for.
const OPEN_FOR: Duration = Duration::from_secs(5 * 60);
/// The addresses Tailscale gives out. A key works only from these.
const TAILNET: &str = "100.64.0.0/10,fd7a:115c:a1e0::/48";
/// What ends the line of a throwaway key, before its id. No line of the person's own ends like it.
const INVITE: &str = "astrolabe-invite-";
/// The most `accept` reads of what the phone sends.
const REQUEST_MAX: u64 = 4096;
/// How long `accept` waits for it, in seconds.
const REQUEST_WAIT: u32 = 20;

/// Why there is no code, by a name the window has words for.
#[derive(Debug, PartialEq)]
enum Why {
    NoTailscale,
    TailscaleOff,
    RemoteLoginOff,
    Failed(String),
}

impl Why {
    fn name(&self) -> &'static str {
        match self {
            Why::NoTailscale => "no_tailscale",
            Why::TailscaleOff => "tailscale_off",
            Why::RemoteLoginOff => "remote_login_off",
            Why::Failed(_) => "failed",
        }
    }
}

impl From<io::Error> for Why {
    fn from(e: io::Error) -> Self {
        Why::Failed(e.to_string())
    }
}

pub(crate) fn phone_main(args: &[String]) -> ExitCode {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    if words[..] == ["asks"] {
        return match crate::asks::serve(&crate::state_dir()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        };
    }
    let Some(places) = Places::live() else {
        eprintln!("this account has no home folder");
        return ExitCode::FAILURE;
    };
    let answer = match words[..] {
        ["code"] => code(&places),
        ["wait", id] if is_id(id) => Ok(wait(&places, id)),
        ["forget", key] if is_phone_key(key) => forget(&places, key),
        ["accept", id] if is_id(id) => {
            println!("{}", accept_main(&places, id));
            return ExitCode::SUCCESS;
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match answer {
        Ok(value) => {
            println!("{value}");
            ExitCode::SUCCESS
        }
        Err(why) => {
            let details = match &why {
                Why::Failed(details) => details.as_str(),
                _ => "",
            };
            println!(
                "{}",
                json!({ "ok": false, "why": why.name(), "details": details })
            );
            ExitCode::from(3)
        }
    }
}

// The files ------------------------------------------------------------------------------------------

/// The two folders this touches. Always the account's own: sshd starts `accept` with none of the
/// window's environment, so an override here would only split the two.
struct Places {
    ssh: PathBuf,
    /// One file per open code (`<id>`, holding when it ends) and per finished one (`<id>.done`).
    state: PathBuf,
}

impl Places {
    fn live() -> Option<Self> {
        let home = crate::mcp::passwd_home()?;
        Some(Places {
            ssh: home.join(".ssh"),
            state: home.join(".local/state/astrolabe/phone"),
        })
    }

    fn keys(&self) -> PathBuf {
        self.ssh.join("authorized_keys")
    }

    fn open_code(&self, id: &str) -> PathBuf {
        self.state.join(id)
    }

    fn done(&self, id: &str) -> PathBuf {
        self.state.join(format!("{id}.done"))
    }

    /// Held while `authorized_keys` is read and written, and while a code is claimed.
    fn lock(&self) -> io::Result<File> {
        private_dir(&self.state)?;
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .open(self.state.join("lock"))?;
        file.lock()?;
        Ok(file)
    }

    /// Rewrites `authorized_keys` through `change`, which gets its bytes. Every line it leaves alone
    /// stays byte for byte. A link is followed, so a file kept elsewhere stays where it is.
    fn change_keys(&self, change: impl FnOnce(&[u8]) -> Vec<u8>) -> io::Result<()> {
        private_dir(&self.ssh)?;
        let named = self.keys();
        let file = match fs::canonicalize(&named) {
            Ok(real) => real,
            Err(e)
                if e.kind() == io::ErrorKind::NotFound && fs::symlink_metadata(&named).is_err() =>
            {
                named
            }
            Err(e) => return Err(e),
        };
        let (old, mode) = match fs::read(&file) {
            Ok(bytes) => (bytes, fs::metadata(&file)?.permissions().mode() & 0o777),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (Vec::new(), 0o600),
            Err(e) => return Err(e),
        };
        let new = change(&old);
        if new == old {
            return Ok(());
        }
        let beside =
            file.with_file_name(format!(".authorized_keys.astrolabe-{}", std::process::id()));
        let written = write_new(&beside, &new, mode).and_then(|()| fs::rename(&beside, &file));
        if written.is_err() {
            let _ = fs::remove_file(&beside);
        }
        written
    }
}

fn private_dir(dir: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(dir)
}

fn write_new(path: &Path, bytes: &[u8], mode: u32) -> io::Result<()> {
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(bytes)?;
    file.set_permissions(fs::Permissions::from_mode(mode))?;
    file.sync_all()
}

/// `old` without its throwaway keys (all of them, since only one code is open at a time), and
/// without the lines `drop` names.
fn without(old: &[u8], drop: impl Fn(&str) -> bool) -> Vec<u8> {
    old.split_inclusive(|b| *b == b'\n')
        .filter(|line| {
            let text = String::from_utf8_lossy(line);
            !is_invite(text.trim()) && !drop(text.trim())
        })
        .collect::<Vec<_>>()
        .concat()
}

/// Both ends of the line [`invite_line`] writes must be there, so no key of the person's own is one.
fn is_invite(line: &str) -> bool {
    line.starts_with("restrict,")
        && line
            .split_whitespace()
            .next_back()
            .and_then(|comment| comment.strip_prefix(INVITE))
            .is_some_and(|id| is_id(id) && line.contains(&format!(" phone accept {id}\" ")))
}

/// `line` on a line of its own at the end.
fn with_line(mut keys: Vec<u8>, line: &str) -> Vec<u8> {
    if keys.last().is_some_and(|b| *b != b'\n') {
        keys.push(b'\n');
    }
    keys.extend_from_slice(line.as_bytes());
    keys.push(b'\n');
    keys
}

// code -----------------------------------------------------------------------------------------------

fn code(places: &Places) -> Result<Value, Why> {
    let tailnet = tailnet()?;
    let host_key = host_key()?;
    let account = account()?;
    let helper = std::env::current_exe()?;
    let id = random_id()?;
    let (public, seed) = throwaway(&places.state)?;
    let until = now() + OPEN_FOR.as_secs();
    let line = invite_line(&helper, &id, until, &public)?;

    let lock = places.lock()?;
    // Codes nobody finished, from windows that are gone.
    for old in fs::read_dir(&places.state)?.flatten() {
        if old
            .file_name()
            .to_str()
            .is_some_and(|name| is_id(name.strip_suffix(".done").unwrap_or(name)))
        {
            let _ = fs::remove_file(old.path());
        }
    }
    write_new(&places.open_code(&id), until.to_string().as_bytes(), 0o600)?;
    places.change_keys(|old| with_line(without(old, |_| false), &line))?;
    drop(lock);

    Ok(json!({
        "ok": true,
        "id": id,
        "code": scan_text(&account, &tailnet.host, &host_key, &seed),
        "mac": tailnet.host.split('.').next().unwrap_or(&tailnet.host),
        "seconds": OPEN_FOR.as_secs(),
    }))
}

/// What the phone scans. The phone reads it in `PhoneInvite` (its own repo): change both together.
fn scan_text(account: &str, host: &str, host_key: &[u8; 32], seed: &[u8; 32]) -> String {
    format!(
        "astrolabe:1/{account}@{host}/{}/{}",
        base64_url(host_key),
        base64_url(seed)
    )
}

/// The throwaway key's line. `restrict` leaves it no terminal and no forwarding, and `command`
/// is run in place of whatever the phone asks for.
fn invite_line(helper: &Path, id: &str, until: u64, public: &[u8; 32]) -> Result<String, Why> {
    let helper = helper.to_str().filter(|path| {
        path.starts_with('/')
            && path
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"/._-+".contains(&b))
    });
    let Some(helper) = helper else {
        // It goes to a shell inside quotes inside a line, so only plain names.
        return Err(Why::Failed(
            "astrolabe-ctl is in a folder with a space or a symbol in its name".into(),
        ));
    };
    Ok(format!(
        "restrict,from=\"{TAILNET}\",expiry-time=\"{}\",command=\"{helper} phone accept {id}\" ssh-ed25519 {} {INVITE}{id}",
        local_stamp(until)?,
        base64(&ed25519_blob(public)),
    ))
}

struct Tailnet {
    host: String,
}

fn tailnet() -> Result<Tailnet, Why> {
    if installed().next().is_none() {
        return Err(Why::NoTailscale);
    }
    // An app that isn't running says so on its error output, and nothing here.
    let status = &["status", "--json", "--peers=false"];
    read_tailnet(&tailscale(status, Duration::from_secs(6)).unwrap_or_default())
}

fn read_tailnet(out: &str) -> Result<Tailnet, Why> {
    let Ok(status) = serde_json::from_str::<Value>(out) else {
        return Err(Why::TailscaleOff);
    };
    if status["BackendState"] != "Running" {
        return Err(Why::TailscaleOff);
    }
    let me = &status["Self"];
    let name = me["DNSName"].as_str().unwrap_or("").trim_end_matches('.');
    let named = status["CurrentTailnet"]["MagicDNSEnabled"].as_bool() == Some(true);
    // The phone calls no other names, so a tailnet with a domain of its own goes by the address.
    let ours = name.to_ascii_lowercase().ends_with(".ts.net");
    let host = if named && ours && is_host(name) {
        name
    } else {
        // An address works without MagicDNS, and Tailscale never changes it.
        let addresses = me["TailscaleIPs"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        addresses
            .iter()
            .filter_map(Value::as_str)
            .find(|a| a.parse::<Ipv4Addr>().is_ok())
            .ok_or(Why::TailscaleOff)?
    };
    Ok(Tailnet {
        host: host.to_ascii_lowercase(),
    })
}

/// Tailscale's own command, wherever it is. The Mac app is that command too, when it is told so.
fn installed() -> impl Iterator<Item = &'static str> {
    [
        "/usr/local/bin/tailscale",
        "/opt/homebrew/bin/tailscale",
        "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
        "/usr/bin/tailscale",
    ]
    .into_iter()
    .filter(|path| Path::new(path).exists())
}

/// What it prints, or None where there is none or it said nothing.
fn tailscale(args: &[&str], limit: Duration) -> Option<String> {
    installed().find_map(|path| {
        let mut command = Command::new(path);
        command.args(args).env("TAILSCALE_BE_CLI", "1");
        run(command, limit).filter(|out| !out.trim().is_empty())
    })
}

/// This Mac's own SSH key, asked of its SSH as the phone will: an answer also means Remote Login is on.
fn host_key() -> Result<[u8; 32], Why> {
    let here = SocketAddr::from((Ipv4Addr::LOCALHOST, 22));
    if TcpStream::connect_timeout(&here, Duration::from_secs(2)).is_err() {
        return Err(Why::RemoteLoginOff);
    }
    let mut scan = Command::new("/usr/bin/ssh-keyscan");
    scan.args(["-T", "5", "-t", "ed25519", "127.0.0.1"]);
    let out = run(scan, Duration::from_secs(8)).unwrap_or_default();
    read_host_key(&out).ok_or_else(|| Why::Failed("this Mac's SSH showed no ed25519 key".into()))
}

fn read_host_key(out: &str) -> Option<[u8; 32]> {
    out.lines().find_map(|line| {
        let mut words = line.split_whitespace().skip(1);
        (words.next()? == "ssh-ed25519").then_some(())?;
        let blob = from_base64(words.next()?)?;
        let key: [u8; 32] = blob.get(blob.len().checked_sub(32)?..)?.try_into().ok()?;
        (blob == ed25519_blob(&key)).then_some(key)
    })
}

fn account() -> Result<String, Why> {
    let mut id = Command::new("/usr/bin/id");
    id.arg("-un");
    let name = run(id, Duration::from_secs(5))
        .unwrap_or_default()
        .trim()
        .to_string();
    if is_host(&name) {
        Ok(name)
    } else {
        Err(Why::Failed(
            "this account's name has a space or a symbol in it".into(),
        ))
    }
}

/// The characters an account or a tailnet name has. The phone reads them by the same rule.
fn is_host(name: &str) -> bool {
    (1..=253).contains(&name.len())
        && !name.starts_with(['-', '.'])
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
}

/// A new ed25519 key: its public half, and the 32 bytes the private one is made from. ssh-keygen
/// makes it, in a private folder that is gone before this returns.
fn throwaway(state: &Path) -> Result<([u8; 32], [u8; 32]), Why> {
    private_dir(state)?;
    let dir = state.join(format!("making-{}", random_id()?));
    DirBuilder::new().mode(0o700).create(&dir)?;
    let file = dir.join("key");
    let made = Command::new("/usr/bin/ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-C", "", "-f"])
        .arg(&file)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .and_then(|_| fs::read_to_string(&file));
    let _ = fs::remove_dir_all(&dir);
    read_private_key(&made?)
        .ok_or_else(|| Why::Failed("ssh-keygen made a key this can't read".into()))
}

/// The two halves in an unencrypted OpenSSH private key file (PROTOCOL.key in OpenSSH's source).
fn read_private_key(pem: &str) -> Option<([u8; 32], [u8; 32])> {
    let body: String = pem
        .lines()
        .filter(|l| !l.starts_with("-----"))
        .map(str::trim)
        .collect();
    let bytes = from_base64(&body)?;
    let mut rest = bytes.strip_prefix(b"openssh-key-v1\0")?;
    for plain in [&b"none"[..], b"none", b""] {
        (take(&mut rest)? == plain).then_some(())?;
    }
    rest = rest.strip_prefix(&[0, 0, 0, 1])?;
    let _public = take(&mut rest)?;
    // Two check numbers, then the key.
    let mut key = take(&mut rest)?.get(8..)?;
    (take(&mut key)? == b"ssh-ed25519").then_some(())?;
    let public: [u8; 32] = take(&mut key)?.try_into().ok()?;
    let private = take(&mut key)?;
    (private.len() == 64 && private[32..] == public).then_some(())?;
    Some((public, private[..32].try_into().ok()?))
}

/// The next length-prefixed string of SSH's wire format.
fn take<'a>(rest: &mut &'a [u8]) -> Option<&'a [u8]> {
    let (length, after) = rest.split_first_chunk::<4>()?;
    let length = u32::from_be_bytes(*length) as usize;
    let field = after.get(..length)?;
    *rest = &after[length..];
    Some(field)
}

fn put(blob: &mut Vec<u8>, field: &[u8]) {
    blob.extend_from_slice(&(field.len() as u32).to_be_bytes());
    blob.extend_from_slice(field);
}

fn ed25519_blob(key: &[u8; 32]) -> Vec<u8> {
    let mut blob = Vec::new();
    put(&mut blob, b"ssh-ed25519");
    put(&mut blob, key);
    blob
}

// accept --------------------------------------------------------------------------------------------

/// One JSON-RPC line in, one out, which is how the phone already talks to a Mac.
fn accept_main(places: &Places, id: &str) -> Value {
    // SAFETY: alarm only sets a timer. A phone that signs in and says nothing ends here.
    unsafe { libc::alarm(REQUEST_WAIT) };
    let mut line = String::new();
    let read = io::stdin().lock().take(REQUEST_MAX).read_line(&mut line);
    // SAFETY: as above; the rest must not be cut off halfway.
    unsafe { libc::alarm(0) };
    if read.is_err() {
        return reply(0, Err("it sent something this Mac can't read".into()));
    }
    let from = std::env::var("SSH_CONNECTION").unwrap_or_default();
    let from = from.split(' ').next().unwrap_or("").to_string();
    accept(places, id, &line, now(), || device(&from))
}

/// Who a tailnet address belongs to, as far as Tailscale says.
#[derive(Debug, PartialEq)]
enum Owner {
    You,
    Unknown,
    Someone,
    /// A server or another shared machine, which belongs to the tailnet and to nobody. No phone is one.
    Tagged,
}

/// The device that scanned, as Tailscale knows it: a name the phone didn't choose for this.
struct Device {
    owner: Owner,
    name: Option<String>,
}

fn accept(
    places: &Places,
    id: &str,
    line: &str,
    now: u64,
    device: impl FnOnce() -> Device,
) -> Value {
    let request: Value = serde_json::from_str(line).unwrap_or(Value::Null);
    let number = request["id"].as_u64().unwrap_or(0);
    if request["method"] != "add_phone" {
        return reply(number, Err("this code only adds a phone".into()));
    }
    let Some(key) = request["params"]["key"]
        .as_str()
        .filter(|k| is_phone_key(k))
    else {
        return reply(
            number,
            Err("that isn't a key made by the Astrolabe app".into()),
        );
    };
    let device = device();
    let refusal = match device.owner {
        Owner::You | Owner::Unknown => None,
        Owner::Someone => Some("that phone is signed in to Tailscale as someone else"),
        Owner::Tagged => Some("that isn't a phone but a tagged device on your tailnet"),
    };
    if let Some(refusal) = refusal {
        return reply(number, Err(refusal.into()));
    }
    let given = request["params"]["name"].as_str().unwrap_or("");
    let name = comment(device.name.as_deref().unwrap_or(given));
    reply(number, add(places, id, key, &name, now))
}

fn add(places: &Places, id: &str, key: &str, name: &str, now: u64) -> Result<(), String> {
    let failed = |e: io::Error| format!("this Mac couldn't save the key: {e}");
    let _lock = places.lock().map_err(failed)?;
    let until = fs::read_to_string(places.open_code(id))
        .ok()
        .and_then(|text| text.parse::<u64>().ok());
    if until.is_none_or(|until| now >= until) {
        return Err("that code was used or ran out, so show a new one on the Mac".into());
    }
    if !is_watched(&places.open_code(id)) {
        return Err("the window with that code was closed, so show a new one on the Mac".into());
    }
    let line = phone_line(key, name);
    places
        .change_keys(|old| {
            // The same phone scanned again: one line for it, not two.
            let kept = without(old, |line| line.split_whitespace().any(|word| word == key));
            with_line(kept, &line)
        })
        .map_err(failed)?;
    // In this order: `wait` takes a code that is neither open nor done for one that was replaced.
    // Whole or not at all, since `wait` is looking for it.
    let half = places.state.join(format!("{id}.new"));
    let _ = write_new(&half, format!("{name}\n{key}").as_bytes(), 0o600)
        .and_then(|()| fs::rename(&half, places.done(id)));
    let _ = fs::remove_file(places.open_code(id));
    Ok(())
}

fn reply(number: u64, result: Result<(), String>) -> Value {
    match result {
        Ok(()) => json!({ "jsonrpc": "2.0", "id": number, "result": { "added": true } }),
        Err(message) => {
            json!({ "jsonrpc": "2.0", "id": number, "error": { "code": 1, "message": message } })
        }
    }
}

/// The line the phone's own key gets: the same one the app's pasted command wrote. Commands stay
/// on, because that is how the phone reaches herdr-core.
fn phone_line(key: &str, name: &str) -> String {
    format!("restrict,from=\"{TAILNET}\" ecdsa-sha2-nistp256 {key} {name}")
}

/// A P-256 public key as OpenSSH writes one, and nothing else: this goes into `authorized_keys`.
fn is_phone_key(text: &str) -> bool {
    let Some(blob) = from_base64(text) else {
        return false;
    };
    let mut rest = &blob[..];
    take(&mut rest) == Some(b"ecdsa-sha2-nistp256")
        && take(&mut rest) == Some(b"nistp256")
        && take(&mut rest).is_some_and(|point| point.len() == 65 && point[0] == 4)
        && rest.is_empty()
        && base64(&blob) == text
}

/// What the key is called: letters, digits, dots and dashes only.
fn comment(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '.')
        .filter(|word| !word.is_empty())
        .collect();
    let joined: String = words.join("-").chars().take(40).collect();
    if joined.is_empty() {
        "astrolabe".into()
    } else {
        format!("astrolabe-{joined}")
    }
}

/// Asks Tailscale whose device `address` is. The code already proves the scan, so an answer that
/// doesn't come stops nobody (sshd may not be allowed to ask the Mac app); the window names what got in.
fn device(address: &str) -> Device {
    let ask = |args: &[&str]| {
        // The phone waits for this, and gives up after ten seconds.
        tailscale(args, Duration::from_secs(2))
            .and_then(|out| serde_json::from_str::<Value>(&out).ok())
            .unwrap_or(Value::Null)
    };
    let phone = match address.parse::<std::net::IpAddr>() {
        Ok(_) => ask(&["whois", "--json", address]),
        Err(_) => Value::Null,
    };
    // With no answer to that one, a second question only spends the phone's time.
    let mac = match phone {
        Value::Null => Value::Null,
        _ => ask(&["status", "--json", "--peers=false"]),
    };
    Device {
        owner: read_owner(&phone, &mac),
        name: read_name(&phone),
    }
}

/// `iphone-15` of `iphone-15.example.ts.net.`
fn read_name(phone: &Value) -> Option<String> {
    let name = phone["Node"]["Name"].as_str()?.split('.').next()?;
    is_host(name).then(|| name.to_string())
}

fn read_owner(phone: &Value, mac: &Value) -> Owner {
    let tagged = |tags: &Value| tags.as_array().is_some_and(|tags| !tags.is_empty());
    let (theirs, yours) = (
        phone["UserProfile"]["ID"].as_u64(),
        mac["Self"]["UserID"].as_u64(),
    );
    match (theirs, yours) {
        _ if tagged(&phone["Node"]["Tags"]) => Owner::Tagged,
        // Nobody's Mac, so there is no login to compare.
        _ if tagged(&mac["Self"]["Tags"]) => Owner::Unknown,
        (Some(theirs), Some(yours)) if theirs == yours => Owner::You,
        (Some(_), Some(_)) => Owner::Someone,
        _ => Owner::Unknown,
    }
}

// wait ----------------------------------------------------------------------------------------------

/// Until the phone is in or the code is over. It then takes the throwaway key out. A window that is
/// closed kills this, and with it the lock that `accept` looks for: the code is dead from then on, and
/// the next one clears its line. An app that dies without killing it leaves it to another parent.
fn wait(places: &Places, id: &str) -> Value {
    let window = std::os::unix::process::parent_id();
    let mut watching = None;
    loop {
        // Again if it was held just then: `accept` takes it for a moment to look.
        watching = watching.or_else(|| {
            let code = File::open(places.open_code(id)).ok()?;
            code.try_lock().is_ok().then_some(code)
        });
        if let Ok(done) = fs::read_to_string(places.done(id)) {
            let _ = fs::remove_file(places.done(id));
            let (name, key) = done.split_once('\n').unwrap_or((&done, ""));
            return json!({ "ok": true, "added": name, "key": key });
        }
        let until = fs::read_to_string(places.open_code(id))
            .ok()
            .and_then(|text| text.parse::<u64>().ok());
        if std::os::unix::process::parent_id() != window {
            close(places, id);
            return json!({ "ok": false, "why": "closed" });
        }
        // Neither open nor done: finished just now, or a newer code replaced it.
        if until.is_none() && !places.done(id).exists() {
            return json!({ "ok": false, "why": "replaced" });
        }
        if until.is_some_and(|until| now() >= until) {
            close(places, id);
            if !places.done(id).exists() {
                return json!({ "ok": false, "why": "expired" });
            }
        }
        std::thread::sleep(Duration::from_millis(300));
    }
}

/// Whether a window is showing the code: `wait` holds a lock on its file for as long as it runs.
fn is_watched(code: &Path) -> bool {
    File::open(code).is_ok_and(|code| matches!(code.try_lock(), Err(fs::TryLockError::WouldBlock)))
}

/// Takes a phone out again. A connection it already has stays until it ends.
fn forget(places: &Places, key: &str) -> Result<Value, Why> {
    let _lock = places.lock()?;
    places.change_keys(|old| {
        old.split_inclusive(|b| *b == b'\n')
            .filter(|line| {
                !String::from_utf8_lossy(line)
                    .split_whitespace()
                    .any(|word| word == key)
            })
            .collect::<Vec<_>>()
            .concat()
    })?;
    Ok(json!({ "ok": true }))
}

fn close(places: &Places, id: &str) {
    let Ok(_lock) = places.lock() else { return };
    // A newer code's key is not this one's to take out.
    if fs::remove_file(places.open_code(id)).is_ok() {
        let _ = places.change_keys(|old| without(old, |_| false));
    }
}

// Small parts ---------------------------------------------------------------------------------------

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// `20261229143000` in the Mac's own time, which is how sshd reads `expiry-time`.
fn local_stamp(at: u64) -> io::Result<String> {
    let at = at as libc::time_t;
    // SAFETY: localtime_r fills the caller's struct and keeps nothing.
    let tm = unsafe {
        let mut tm = std::mem::zeroed::<libc::tm>();
        if libc::localtime_r(&at, &mut tm).is_null() {
            return Err(io::Error::last_os_error());
        }
        tm
    };
    Ok(format!(
        "{:04}{:02}{:02}{:02}{:02}{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec
    ))
}

fn random_id() -> io::Result<String> {
    let mut bytes = [0u8; 8];
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

fn is_id(text: &str) -> bool {
    text.len() == 16
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// What `command` prints, whatever its exit status; None when it can't start or outlasts `limit`.
fn run(mut command: Command, limit: Duration) -> Option<String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut out = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = out.read_to_string(&mut text);
        text
    });
    let end = Instant::now() + limit;
    while child.try_wait().ok()?.is_none() {
        if Instant::now() >= end {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    reader.join().ok()
}

const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().fold(0u32, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - chunk.len()));
        for i in 0..4 {
            let letter = LETTERS[(n >> (18 - 6 * i)) as usize & 63] as char;
            text.push(if i <= chunk.len() { letter } else { '=' });
        }
    }
    text
}

/// The same for a code: no `+`, `/` or `=`.
fn base64_url(bytes: &[u8]) -> String {
    base64(bytes)
        .trim_end_matches('=')
        .replace('+', "-")
        .replace('/', "_")
}

fn from_base64(text: &str) -> Option<Vec<u8>> {
    let letters = text.trim_end_matches('=').as_bytes();
    if !text.len().is_multiple_of(4) || text.len() - letters.len() > 2 {
        return None;
    }
    let mut bytes = Vec::with_capacity(letters.len() * 3 / 4);
    let (mut held, mut bits) = (0u32, 0);
    for letter in letters {
        let value = LETTERS.iter().position(|l| l == letter)? as u32;
        held = held << 6 | value;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            bytes.push((held >> bits) as u8);
            held &= (1 << bits) - 1;
        }
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0123456789abcdef";

    /// Folders of a test's own, gone when it ends.
    struct Home(Places, Option<File>);

    fn whose(owner: Owner) -> Device {
        Device { owner, name: None }
    }

    impl Home {
        fn new(test: &str) -> Self {
            let root =
                std::env::temp_dir().join(format!("astrolabe-phone-{test}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            let places = Places {
                ssh: root.join("ssh"),
                state: root.join("state"),
            };
            Home(places, None)
        }

        /// With `keys` listed, and a code open until `until` in a window.
        fn open(test: &str, keys: &str, until: u64) -> Self {
            let mut home = Home::new(test);
            private_dir(&home.0.ssh).unwrap();
            private_dir(&home.0.state).unwrap();
            fs::write(home.0.keys(), keys).unwrap();
            fs::write(home.0.open_code(ID), until.to_string()).unwrap();
            let window = File::open(home.0.open_code(ID)).unwrap();
            window.lock().unwrap();
            home.1 = Some(window);
            home
        }

        fn keys(&self) -> String {
            fs::read_to_string(self.0.keys()).unwrap()
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(self.0.ssh.parent().unwrap());
        }
    }

    fn phone_key(fill: u8) -> String {
        let mut blob = Vec::new();
        put(&mut blob, b"ecdsa-sha2-nistp256");
        put(&mut blob, b"nistp256");
        let mut point = vec![4];
        point.extend([fill; 64]);
        put(&mut blob, &point);
        base64(&blob)
    }

    fn ask(key: &str) -> String {
        json!({ "jsonrpc": "2.0", "id": 1, "method": "add_phone", "params": { "key": key, "name": "Cameron's iPhone" } }).to_string()
    }

    fn invite() -> String {
        invite_line(
            Path::new("/opt/bin/astrolabe-ctl"),
            ID,
            1_900_000_000,
            &[7; 32],
        )
        .unwrap()
    }

    #[test]
    fn a_scan_swaps_the_throwaway_key_for_the_phones_own() {
        let mine = "ssh-ed25519 AAAAmine me@laptop";
        let home = Home::open("swap", &format!("# my keys\n{mine}\n{}\n", invite()), 100);
        let said = accept(&home.0, ID, &ask(&phone_key(1)), 99, || whose(Owner::You));
        assert_eq!(
            said,
            json!({ "jsonrpc": "2.0", "id": 1, "result": { "added": true } })
        );
        let line = phone_line(&phone_key(1), "astrolabe-cameron-s-iphone");
        assert_eq!(home.keys(), format!("# my keys\n{mine}\n{line}\n"));
        assert_eq!(
            wait(&home.0, ID),
            json!({ "ok": true, "added": "astrolabe-cameron-s-iphone", "key": phone_key(1) })
        );
    }

    #[test]
    fn a_code_works_once() {
        let home = Home::open("once", "", 100);
        assert!(
            accept(&home.0, ID, &ask(&phone_key(1)), 1, || whose(Owner::You))["result"].is_object()
        );
        let before = home.keys();
        assert!(
            accept(&home.0, ID, &ask(&phone_key(2)), 1, || whose(Owner::You))["error"].is_object()
        );
        assert_eq!(home.keys(), before);
    }

    #[test]
    fn a_code_dies_with_its_window() {
        let mut home = Home::open("closed", "", u64::MAX);
        home.1 = None;
        let scan = |home: &Home| accept(&home.0, ID, &ask(&phone_key(1)), 1, || whose(Owner::You));
        assert!(scan(&home)["error"].is_object());
        assert_eq!(home.keys(), "");
        // `wait` is what keeps it open.
        std::thread::scope(|s| {
            let window = s.spawn(|| wait(&home.0, ID));
            while !is_watched(&home.0.open_code(ID)) {
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(scan(&home)["result"].is_object());
            assert_eq!(window.join().unwrap()["ok"], true);
        });
    }

    #[test]
    fn a_phone_is_called_what_tailscale_calls_it_and_can_be_taken_out() {
        let home = Home::open("forget", "mine\n", 100);
        accept(&home.0, ID, &ask(&phone_key(1)), 1, || Device {
            owner: Owner::You,
            name: Some("iphone-15".into()),
        });
        assert!(home.keys().ends_with(" astrolabe-iphone-15\n"));
        forget(&home.0, &phone_key(2)).unwrap();
        assert!(home.keys().ends_with(" astrolabe-iphone-15\n"));
        forget(&home.0, &phone_key(1)).unwrap();
        assert_eq!(home.keys(), "mine\n");
    }

    #[test]
    fn a_code_that_ran_out_adds_nothing() {
        let home = Home::open("late", "", 100);
        assert!(
            accept(&home.0, ID, &ask(&phone_key(1)), 100, || whose(Owner::You))["error"]
                .is_object()
        );
        assert_eq!(home.keys(), "");
    }

    #[test]
    fn a_phone_of_someone_elses_is_refused_and_an_unanswered_question_is_not() {
        let home = Home::open("owner", "", 100);
        assert!(
            accept(&home.0, ID, &ask(&phone_key(1)), 1, || whose(
                Owner::Someone
            ))["error"]
                .is_object()
        );
        assert_eq!(home.keys(), "");
        assert!(
            accept(&home.0, ID, &ask(&phone_key(1)), 1, || whose(
                Owner::Unknown
            ))["result"]
                .is_object()
        );
    }

    #[test]
    fn the_same_phone_scanned_again_keeps_one_line() {
        let home = Home::open(
            "again",
            &format!("{}\n", phone_line(&phone_key(1), "astrolabe-old")),
            100,
        );
        accept(&home.0, ID, &ask(&phone_key(1)), 1, || whose(Owner::You));
        assert_eq!(
            home.keys(),
            format!(
                "{}\n",
                phone_line(&phone_key(1), "astrolabe-cameron-s-iphone")
            )
        );
    }

    #[test]
    fn only_a_key_the_app_makes_is_listed() {
        assert!(is_phone_key(&phone_key(9)));
        let mut compressed = Vec::new();
        put(&mut compressed, b"ecdsa-sha2-nistp256");
        put(&mut compressed, b"nistp256");
        put(&mut compressed, &[2; 33]);
        let extra = base64(&[from_base64(&phone_key(9)).unwrap(), vec![0; 3]].concat());
        let other = base64(&ed25519_blob(&[1; 32]));
        for bad in [
            "",
            "AAAA",
            &other,
            &base64(&compressed),
            &extra,
            &format!("{}\nssh-rsa AAAA", phone_key(9)),
            &format!("{} x", phone_key(9)),
        ] {
            assert!(!is_phone_key(bad), "{bad}");
        }
        let home = Home::open("bad-key", "", 100);
        assert!(
            accept(&home.0, ID, &ask("x\nssh-rsa AAAA"), 1, || whose(
                Owner::You
            ))["error"]
                .is_object()
        );
        assert!(accept(&home.0, ID, "not json", 1, || whose(Owner::You))["error"].is_object());
        assert!(
            accept(
                &home.0,
                ID,
                &ask(&phone_key(1)).replace("add_phone", "hello"),
                1,
                || whose(Owner::You)
            )["error"]
                .is_object()
        );
        assert_eq!(home.keys(), "");
    }

    #[test]
    fn a_name_cant_leave_its_place_in_the_line() {
        assert_eq!(
            comment("Cameron\u{2019}s iPhone 17"),
            "astrolabe-cameron-s-iphone-17"
        );
        assert_eq!(comment("x\nssh-rsa AAAA\" \t"), "astrolabe-x-ssh-rsa-aaaa");
        assert_eq!(comment("日本"), "astrolabe");
        // And it can't make the phone's line read as a throwaway one, which the next code takes out.
        assert!(!is_invite(&phone_line(
            &phone_key(1),
            &comment(&format!("invite {ID}"))
        )));
    }

    #[test]
    fn only_throwaway_lines_are_taken_out_and_the_rest_stays_byte_for_byte() {
        let kept = b"# note\r\n\n  ssh-rsa AAAA \xff me\nssh-ed25519 AAAA astrolabe-invite-mine\nno-newline-at-the-end";
        let mut all = kept.to_vec();
        assert_eq!(without(&all, |_| false), kept);
        all = with_line(all, &invite());
        assert_eq!(without(&all, |_| false), [&kept[..], b"\n"].concat());
    }

    #[test]
    fn a_linked_file_stays_where_it_is_and_keeps_its_mode() {
        let home = Home::new("link");
        private_dir(&home.0.ssh).unwrap();
        private_dir(&home.0.state).unwrap();
        let real = home.0.state.join("elsewhere");
        fs::write(&real, "one\n").unwrap();
        fs::set_permissions(&real, fs::Permissions::from_mode(0o644)).unwrap();
        std::os::unix::fs::symlink(&real, home.0.keys()).unwrap();
        home.0
            .change_keys(|old| with_line(old.to_vec(), "two"))
            .unwrap();
        assert!(fs::symlink_metadata(home.0.keys()).unwrap().is_symlink());
        assert_eq!(fs::read_to_string(&real).unwrap(), "one\ntwo\n");
        assert_eq!(
            fs::metadata(&real).unwrap().permissions().mode() & 0o777,
            0o644
        );
        // A link to nothing is the person's to sort out, not ours to replace.
        fs::remove_file(&real).unwrap();
        assert!(
            home.0
                .change_keys(|old| with_line(old.to_vec(), "two"))
                .is_err()
        );
    }

    #[test]
    fn a_first_key_makes_the_folder_and_the_file_private() {
        let home = Home::new("first");
        home.0
            .change_keys(|old| with_line(old.to_vec(), "one"))
            .unwrap();
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&home.0.ssh), mode(&home.0.keys())), (0o700, 0o600));
    }

    #[test]
    fn waiting_ends_when_the_code_does_and_clears_its_key() {
        let home = Home::open("expire", &format!("mine\n{}\n", invite()), 1);
        assert_eq!(wait(&home.0, ID)["why"], "expired");
        assert_eq!(home.keys(), "mine\n");
        assert_eq!(wait(&home.0, ID)["why"], "replaced");
    }

    #[test]
    fn a_throwaway_key_can_only_do_one_thing_from_a_tailnet_for_a_while() {
        let line = invite();
        assert!(is_invite(&line));
        assert!(
            line.starts_with(
                "restrict,from=\"100.64.0.0/10,fd7a:115c:a1e0::/48\",expiry-time=\"20"
            )
        );
        assert!(line.contains(
            ",command=\"/opt/bin/astrolabe-ctl phone accept 0123456789abcdef\" ssh-ed25519 AAAA"
        ));
        for bad in [
            "/opt/my apps/astrolabe-ctl",
            "/opt/a\"b",
            "/opt/$HOME/x",
            "relative",
        ] {
            assert!(
                invite_line(Path::new(bad), ID, 1, &[7; 32]).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn the_mac_is_named_by_its_tailnet_name_or_its_address() {
        let status = |running: &str, dns: bool| {
            json!({ "BackendState": running, "CurrentTailnet": { "MagicDNSEnabled": dns },
                "Self": { "DNSName": "Studio.example.ts.net.", "TailscaleIPs": ["fd7a:115c:a1e0::1", "100.100.1.2"] } }).to_string()
        };
        assert_eq!(
            read_tailnet(&status("Running", true)).unwrap().host,
            "studio.example.ts.net"
        );
        assert_eq!(
            read_tailnet(&status("Running", false)).unwrap().host,
            "100.100.1.2"
        );
        // The phone refuses a name outside ts.net.
        let own_domain = status("Running", true).replace("example.ts.net", "mesh.example.com");
        assert_eq!(read_tailnet(&own_domain).unwrap().host, "100.100.1.2");
        assert_eq!(read_tailnet("").err(), Some(Why::TailscaleOff));
        assert_eq!(
            read_tailnet(&status("Stopped", true)).err(),
            Some(Why::TailscaleOff)
        );
        assert_eq!(
            read_tailnet("Tailscale is stopped.").err(),
            Some(Why::TailscaleOff)
        );
    }

    #[test]
    fn a_phone_is_yours_when_its_login_is_the_macs() {
        let mac = json!({ "Self": { "UserID": 7 } });
        let phone =
            |id: u64, tags: Value| json!({ "Node": { "Tags": tags }, "UserProfile": { "ID": id } });
        assert_eq!(read_owner(&phone(7, Value::Null), &mac), Owner::You);
        assert_eq!(read_owner(&phone(8, Value::Null), &mac), Owner::Someone);
        assert_eq!(
            read_owner(&phone(8, json!(["tag:phone"])), &mac),
            Owner::Tagged
        );
        assert_eq!(read_owner(&Value::Null, &mac), Owner::Unknown);
        let nobodys = json!({ "Self": { "UserID": 9, "Tags": ["tag:mac"] } });
        assert_eq!(read_owner(&phone(8, Value::Null), &nobodys), Owner::Unknown);
        let named = json!({ "Node": { "Name": "iphone-15.example.ts.net." } });
        assert_eq!(read_name(&named).as_deref(), Some("iphone-15"));
        assert_eq!(read_name(&Value::Null), None);
    }

    #[test]
    fn ssh_keygens_key_is_read_in_both_halves() {
        let home = Home::new("keygen");
        let (public, seed) = throwaway(&home.0.state).unwrap();
        assert_ne!(public, seed);
        // Its folder is gone.
        assert_eq!(fs::read_dir(&home.0.state).unwrap().count(), 0);
    }

    #[test]
    fn the_host_key_is_read_from_a_scan() {
        let blob = base64(&ed25519_blob(&[5; 32]));
        assert_eq!(
            read_host_key(&format!(
                "# 127.0.0.1:22 SSH-2.0\n127.0.0.1 ssh-ed25519 {blob}\n"
            )),
            Some([5; 32])
        );
        assert_eq!(read_host_key("127.0.0.1 ssh-rsa AAAA"), None);
        assert_eq!(read_host_key(""), None);
    }

    /// Pinned here and in the phone's own tests: the two must read each other.
    #[test]
    fn the_code_reads_as_the_phone_expects() {
        assert_eq!(
            scan_text("you", "studio.example.ts.net", &[0xfb; 32], &[1; 32]),
            "astrolabe:1/you@studio.example.ts.net/-_v7-_v7-_v7-_v7-_v7-_v7-_v7-_v7-_v7-_v7-_s/AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE"
        );
    }

    #[test]
    fn base64_goes_both_ways() {
        for (bytes, text) in [
            (&b""[..], ""),
            (b"f", "Zg=="),
            (b"fo", "Zm8="),
            (b"foo", "Zm9v"),
            (&[0xfb, 0xff], "+/8="),
        ] {
            assert_eq!(base64(bytes), text);
            assert_eq!(from_base64(text).as_deref(), Some(bytes));
        }
        for bad in ["Zg", "Zg=", "Z===", "Zm9v!AAA", "Zm 9"] {
            assert_eq!(from_base64(bad), None, "{bad}");
        }
    }
}
