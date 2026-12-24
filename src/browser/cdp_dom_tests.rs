//! Real `WKWebView` integration tests for `webkit.js` `display: contents`,
//! `DOM.getContentQuads`, and `DOM.getNodeForLocation` (issues #550, #551).
//!
//! Rust's default `libtest` harness executes `#[test]` functions on worker
//! threads even under `--test-threads=1`, so `MainThreadMarker::new()` is
//! `None` inside a `#[test]`. To exercise the real macOS `WKWebView`,
//! `WKContentWorld`, `WKUserScript`, and `callAsyncJavaScript` on the true
//! AppKit main thread without editing `Cargo.toml`, this test compiles and
//! runs a small Objective-C probe linked against `AppKit` and `WebKit` that
//! loads the exact `src/browser/webkit.js` and fixture HTML, invokes
//! `globalThis.__cdp`, and prints JSON back for Rust to shape (`ax_tree`) and
//! assert on.

use std::path::PathBuf;
use std::process::Command;

use serde_json::Value;

use super::{GOT, RUNTIME_FOR_TEST, SCOPE, ax_tree, spliced_in};

const FIXTURE_HTML: &str = r#"<!doctype html>
<html>
<head><meta charset="utf-8"><title>CDP DOM fixture</title></head>
<body style="margin: 16px; font-family: -apple-system, sans-serif;">
  <div style="display: contents">
    <button id="vis-btn" type="button" style="display: inline-block; width: 180px; height: 40px;">Visible In Contents</button>
  </div>
  <div style="display: none">
    <div style="display: contents">
      <button id="hid-none" type="button">Hidden Display None</button>
    </div>
  </div>
  <div style="display: contents; visibility: hidden">
    <button id="hid-vis" type="button">Hidden Visibility</button>
  </div>
  <div style="display: contents" aria-hidden="true">
    <button id="hid-aria" type="button">Hidden Aria</button>
  </div>
  <div style="display: contents" hidden>
    <button id="hid-attr" type="button">Hidden Attr</button>
  </div>
  <div style="margin-top: 12px;">
    <a id="contents-link" style="display: contents" href="https://example.com"><span>Link In Contents</span></a>
  </div>
  <div style="margin-top: 12px;">
    <a id="direct-text-link" style="display: contents" href="https://example.com">Direct Text Link</a>
  </div>
  <iframe id="chat" style="width: 300px; height: 120px; border: 3px solid" srcdoc="<!doctype html><title>Chat</title><button id=send>Send</button><a id=__herdr_got></a><iframe name=defaultView></iframe><script>var held = 'page global', __herdr_got = 1</script>"></iframe>
</body>
</html>"#;

const OBJC_PROBE: &str = r##"
#import <AppKit/AppKit.h>
#import <Foundation/Foundation.h>
#import <WebKit/WebKit.h>

static void fail(NSString *msg) {
  fprintf(stderr, "%s\n", msg.UTF8String);
  exit(1);
}

static BOOL pumpUntil(NSTimeInterval timeout, BOOL (^done)(void)) {
  NSDate *deadline = [NSDate dateWithTimeIntervalSinceNow:timeout];
  while (!done()) {
    if ([deadline timeIntervalSinceNow] <= 0) return NO;
    [[NSRunLoop currentRunLoop] runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.01]];
  }
  return YES;
}

static id evalWorldJSON(WKWebView *web, WKContentWorld *world, NSString *body) {
  __block BOOL finished = NO;
  __block id parsed = nil;
  __block NSString *errMsg = nil;
  [web callAsyncJavaScript:body
                 arguments:nil
                   inFrame:nil
            inContentWorld:world
         completionHandler:^(id result, NSError *error) {
           if (error) {
             id jsMsg = error.userInfo[@"WKJavaScriptExceptionMessage"];
             errMsg = [jsMsg isKindOfClass:[NSString class]] ? jsMsg : error.localizedDescription;
           } else if ([result isKindOfClass:[NSString class]]) {
             NSError *jerr = nil;
             parsed = [NSJSONSerialization JSONObjectWithData:[(NSString *)result dataUsingEncoding:NSUTF8StringEncoding]
                                                      options:NSJSONReadingFragmentsAllowed
                                                        error:&jerr];
             if (jerr) errMsg = [NSString stringWithFormat:@"bad JSON: %@ (%@)", jerr.localizedDescription, result];
           }
           finished = YES;
         }];
  if (!pumpUntil(10.0, ^BOOL { return finished; })) {
    fail(@"timed out waiting for WKWebView JS evaluation");
  }
  if (errMsg) fail([NSString stringWithFormat:@"WKWebView JS error: %@", errMsg]);
  return parsed;
}

static id cdpCall(WKWebView *web, WKContentWorld *world, NSString *op, NSDictionary *params) {
  NSError *jerr = nil;
  NSData *pdata = [NSJSONSerialization dataWithJSONObject:(params ?: @{}) options:0 error:&jerr];
  if (jerr) fail(jerr.localizedDescription);
  NSString *pjson = [[NSString alloc] initWithData:pdata encoding:NSUTF8StringEncoding];
  NSString *body = [NSString stringWithFormat:
    @"if (!globalThis.__cdp) throw new Error('missing __cdp');\n"
     "const p = %@;\n"
     "try { return JSON.stringify(await globalThis.__cdp['%@'](p)); }\n"
     "catch (e) { return JSON.stringify({ __error: String((e && e.message) || e) }); }",
    pjson, op];
  id out = evalWorldJSON(web, world, body);
  if ([out isKindOfClass:[NSDictionary class]] && out[@"__error"]) {
    fail([NSString stringWithFormat:@"__cdp.%@ failed: %@", op, out[@"__error"]]);
  }
  return out;
}

int main(int argc, const char *argv[]) {
  @autoreleasepool {
    if (argc != 5) fail(@"usage: probe <webkit.js> <fixture.html> <frame world body> <frame page body>");
    NSError *err = nil;
    NSString *runtimeJS = [NSString stringWithContentsOfFile:[NSString stringWithUTF8String:argv[1]]
                                                    encoding:NSUTF8StringEncoding
                                                       error:&err];
    if (err || !runtimeJS) fail([NSString stringWithFormat:@"read webkit.js: %@", err]);
    NSString *html = [NSString stringWithContentsOfFile:[NSString stringWithUTF8String:argv[2]]
                                               encoding:NSUTF8StringEncoding
                                                  error:&err];
    if (err || !html) fail([NSString stringWithFormat:@"read fixture.html: %@", err]);

    NSString *frameWorldJS = [NSString stringWithContentsOfFile:[NSString stringWithUTF8String:argv[3]] encoding:NSUTF8StringEncoding error:&err];
    if (err || !frameWorldJS) fail([NSString stringWithFormat:@"read frame world body: %@", err]);
    NSString *framePageJS = [NSString stringWithContentsOfFile:[NSString stringWithUTF8String:argv[4]] encoding:NSUTF8StringEncoding error:&err];
    if (err || !framePageJS) fail([NSString stringWithFormat:@"read frame page body: %@", err]);

    [NSApplication sharedApplication];
    NSRect frame = NSMakeRect(0, 0, 800, 600);
    WKWebViewConfiguration *config = [[WKWebViewConfiguration alloc] init];
    WKContentWorld *world = [WKContentWorld worldWithName:@"herdr-cdp-test"];
    WKUserScript *script = [[WKUserScript alloc] initWithSource:runtimeJS
                                                  injectionTime:WKUserScriptInjectionTimeAtDocumentStart
                                               forMainFrameOnly:YES
                                                 inContentWorld:world];
    [config.userContentController addUserScript:script];

    WKWebView *web = [[WKWebView alloc] initWithFrame:frame configuration:config];
    NSWindow *window = [[NSWindow alloc] initWithContentRect:frame
                                                   styleMask:NSWindowStyleMaskTitled
                                                     backing:NSBackingStoreBuffered
                                                       defer:NO];
    [window setReleasedWhenClosed:NO];
    [window setContentView:web];
    [web loadHTMLString:html baseURL:nil];

    BOOL loaded = pumpUntil(10.0, ^BOOL {
      id v = evalWorldJSON(web, world,
        @"return JSON.stringify(document.readyState === 'complete' && !!document.getElementById('vis-btn') && !!globalThis.__cdp"
         " && !!document.getElementById('chat').contentDocument?.getElementById('send'));");
      return [v isKindOfClass:[NSNumber class]] && [(NSNumber *)v boolValue];
    });
    if (!loaded) fail(@"fixture HTML failed to finish loading in WKWebView");

    NSDictionary *rawAX = cdpCall(web, world, @"getFullAXTree", @{});
    NSDictionary *doc = cdpCall(web, world, @"getDocument", @{ @"depth": @0 });
    NSNumber *rootId = doc[@"root"][@"nodeId"];
    NSNumber *visId = cdpCall(web, world, @"querySelector", @{ @"nodeId": rootId, @"selector": @"#vis-btn" })[@"nodeId"];
    NSDictionary *visQuads = cdpCall(web, world, @"getContentQuads", @{ @"backendNodeId": visId });
    NSArray *q = visQuads[@"quads"][0];
    double cx = ([q[0] doubleValue] + [q[2] doubleValue]) / 2.0;
    double cy = ([q[1] doubleValue] + [q[5] doubleValue]) / 2.0;
    NSDictionary *hit = cdpCall(web, world, @"getNodeForLocation", @{
      @"x": @(cx),
      @"y": @(cy),
      @"includeUserAgentShadowDOM": @NO,
      @"ignorePointerEventsNone": @NO,
    });
    NSNumber *hidId = cdpCall(web, world, @"querySelector", @{ @"nodeId": rootId, @"selector": @"#hid-none" })[@"nodeId"];
    NSDictionary *hidQuads = cdpCall(web, world, @"getContentQuads", @{ @"backendNodeId": hidId });
    NSNumber *linkId = cdpCall(web, world, @"querySelector", @{ @"nodeId": rootId, @"selector": @"#contents-link" })[@"nodeId"];
    NSDictionary *linkQuads = cdpCall(web, world, @"getContentQuads", @{ @"backendNodeId": linkId });
    NSNumber *directLinkId = cdpCall(web, world, @"querySelector", @{ @"nodeId": rootId, @"selector": @"#direct-text-link" })[@"nodeId"];
    NSDictionary *directLinkQuads = cdpCall(web, world, @"getContentQuads", @{ @"backendNodeId": directLinkId });

    NSDictionary *report = @{
      @"rawAX": rawAX,
      @"visId": visId,
      @"visQuads": visQuads,
      @"hit": hit,
      @"hidQuads": hidQuads,
      @"linkQuads": linkQuads,
      @"directLinkQuads": directLinkQuads,
      @"frameWorld": evalWorldJSON(web, world, frameWorldJS) ?: @{},
      @"framePage": evalWorldJSON(web, WKContentWorld.pageWorld, framePageJS) ?: @{},
    };
    NSData *out = [NSJSONSerialization dataWithJSONObject:report options:0 error:&err];
    if (err || !out) fail([NSString stringWithFormat:@"serialize report: %@", err]);
    fwrite(out.bytes, 1, out.length, stdout);
    fflush(stdout);

    [web stopLoading];
    [window close];
  }
  return 0;
}
"##;

struct TempDir(PathBuf);
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn display_contents_and_quads_in_wkwebview() {
    let dir = TempDir(std::env::temp_dir().join(format!(
        "herdr-cdp-dom-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos()
    )));
    std::fs::create_dir_all(&dir.0).expect("create temp dir");
    let src_m = dir.0.join("probe.m");
    let bin = dir.0.join("probe");
    let js = dir.0.join("webkit.js");
    let html = dir.0.join("fixture.html");
    std::fs::write(&src_m, OBJC_PROBE).expect("write probe.m");
    std::fs::write(&js, RUNTIME_FOR_TEST).expect("write webkit.js");
    std::fs::write(&html, FIXTURE_HTML).expect("write fixture.html");
    // herdr-app#231: what webkit.rs runs for an agent's code in a frame, in each world.
    let (frame_world, frame_page) = (dir.0.join("frame-world.js"), dir.0.join("frame-page.js"));
    let in_frame = spliced_in("[document.title, location.href, this === window, typeof held]");
    let world_body = format!(
        r#"const cdp = globalThis.__cdp;
const frame = cdp.frames({{}}).frames[0];
const {{ executionContextId }} = cdp.createIsolatedWorld({{ frameId: frame.id }});
const {SCOPE} = cdp.scope({{ contextId: executionContextId }});
{in_frame}
const iframe = document.getElementById("chat"), send = iframe.contentDocument.getElementById("send");
const box = iframe.getBoundingClientRect(), own = send.getBoundingClientRect();
const button = cdp.getFullAXTree({{ frameId: frame.id }}).nodes.find((n) => n[1] === "button");
const quad = cdp.getContentQuads({{ backendNodeId: button[0] }}).quads[0];
const hit = cdp.getNodeForLocation({{ x: (quad[0] + quad[2]) / 2, y: (quad[1] + quad[5]) / 2 }});
return JSON.stringify({{ ran: {GOT}.ok, frame, path: cdp.framePath({{ contextId: executionContextId }}).path, button, hit,
  corner: [quad[0] - (box.left + 3 + own.left), quad[1] - (box.top + 3 + own.top)] }});"#
    );
    std::fs::write(&frame_world, world_body).expect("write frame-world.js");
    std::fs::write(&frame_page, format!("const {SCOPE} = window[0];\n{in_frame}return JSON.stringify({{ ran: {GOT}.ok }});")).expect("write frame-page.js");

    let cc = Command::new("/usr/bin/clang")
        .args(["-fobjc-arc", "-framework", "AppKit", "-framework", "Foundation", "-framework", "WebKit"])
        .arg(&src_m)
        .arg("-o")
        .arg(&bin)
        .output()
        .expect("compile ObjC WKWebView probe");
    assert!(
        cc.status.success(),
        "clang failed ({}):\n{}",
        cc.status,
        String::from_utf8_lossy(&cc.stderr)
    );

    let run = Command::new(&bin)
        .arg(&js)
        .arg(&html)
        .arg(&frame_world)
        .arg(&frame_page)
        .output()
        .expect("run ObjC WKWebView probe");
    assert!(
        run.status.success(),
        "WKWebView probe failed ({}):\nstderr:\n{}\nstdout:\n{}",
        run.status,
        String::from_utf8_lossy(&run.stderr),
        String::from_utf8_lossy(&run.stdout)
    );

    let report: Value = serde_json::from_slice(&run.stdout).expect("parse probe JSON");

    // #550: AX tree includes Visible In Contents and excludes all 4 hidden buttons.
    let shaped = ax_tree(&report["rawAX"]).expect("ax_tree shaping");
    let names: Vec<&str> = shaped["nodes"]
        .as_array()
        .expect("nodes array")
        .iter()
        .filter_map(|n| n.pointer("/name/value").and_then(Value::as_str))
        .collect();
    assert!(names.contains(&"Visible In Contents"), "missing Visible In Contents in AX names: {names:?}");
    for hidden_name in ["Hidden Display None", "Hidden Visibility", "Hidden Aria", "Hidden Attr"] {
        assert!(!names.contains(&hidden_name), "hidden button {hidden_name:?} leaked into AX names: {names:?}");
    }

    // #551: getContentQuads for visible button returns non-empty 8-number quads with positive area.
    let vis_id = report["visId"].as_i64().expect("visId");
    let vis_quads = report["visQuads"]["quads"].as_array().expect("visQuads.quads");
    assert!(!vis_quads.is_empty(), "expected non-empty quads for #vis-btn");
    let q = vis_quads[0].as_array().expect("quad array");
    assert_eq!(q.len(), 8, "quad must have 8 numbers: {q:?}");
    let x0 = q[0].as_f64().expect("x0");
    let y0 = q[1].as_f64().expect("y0");
    let x1 = q[2].as_f64().expect("x1");
    let y2 = q[5].as_f64().expect("y2");
    assert!(x1 > x0 && y2 > y0, "quad must have positive area: {q:?}");

    // #551: getNodeForLocation at #vis-btn center matches #vis-btn and frameId "F1".
    let hit = &report["hit"];
    assert_eq!(hit["frameId"], "F1", "unexpected frameId: {hit}");
    assert_eq!(hit["backendNodeId"].as_i64(), Some(vis_id), "unexpected backendNodeId: {hit} (expected {vis_id})");
    assert_eq!(hit["nodeId"].as_i64(), Some(vis_id), "unexpected nodeId: {hit} (expected {vis_id})");

    // #551: display:none element returns empty quads (no error).
    let hid_quads = report["hidQuads"]["quads"].as_array().expect("hidQuads.quads");
    assert!(hid_quads.is_empty(), "expected empty quads for display:none button, got {hid_quads:?}");

    // #551: <a style="display: contents"><span>Link In Contents</span></a> returns non-empty quads.
    let link_quads = report["linkQuads"]["quads"].as_array().expect("linkQuads.quads");
    assert!(!link_quads.is_empty(), "expected non-empty quads for display:contents <a> wrapping <span>");
    assert_eq!(link_quads[0].as_array().expect("link quad").len(), 8);

    // #551: <a style="display: contents">Direct Text Link</a> returns non-empty quads.
    let direct_link_quads = report["directLinkQuads"]["quads"].as_array().expect("directLinkQuads.quads");
    assert!(!direct_link_quads.is_empty(), "expected non-empty quads for display:contents <a> wrapping direct text");
    assert_eq!(direct_link_quads[0].as_array().expect("direct link quad").len(), 8);

    // herdr-app#231: code runs in the frame's window (the page's globals only in
    // the page world), and the frame's button is where the page draws it.
    let world = &report["frameWorld"];
    assert_eq!(world["ran"], serde_json::json!(["Chat", "about:srcdoc", true, "undefined"]), "{world}");
    assert_eq!(report["framePage"]["ran"], serde_json::json!(["Chat", "about:srcdoc", true, "string"]), "{report}");
    assert_eq!(world["path"], serde_json::json!([0]), "{world}");
    assert_eq!(world["button"][2], "Send", "{world}");
    assert_eq!((&world["hit"]["backendNodeId"], &world["hit"]["frameId"]), (&world["button"][0], &world["frame"]["id"]), "{world}");
    for d in world["corner"].as_array().expect("corner") {
        assert!(d.as_f64().expect("offset").abs() < 1.0, "the frame's button is off its place in the page: {world}");
    }
}
