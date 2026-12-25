// Runs first in an extension's background page and popup (webkit_ext_compat.rs).
// WebKit lacks some Chrome APIs. An extension that adds a listener to one while
// it starts throws, and never finishes starting. This fills in quiet versions:
// no event ever fires, and questions get the answer that means "not available".
(() => {
  const api = globalThis.chrome || globalThis.browser;
  if (!api || location.protocol !== "webkit-extension:") return;

  const event = () => ({ addListener() {}, removeListener() {}, hasListener: () => false, hasListeners: () => false });
  // Chrome calls take a callback last, or return a promise without one.
  const answer = (value) => (...args) => {
    const callback = args.at(-1);
    if (typeof callback !== "function") return Promise.resolve(value);
    queueMicrotask(() => callback(value));
  };
  const refuse = (what) => () => Promise.reject(new Error(`${what} is not available in this browser`));
  const setting = () => ({
    get: answer({ value: false, levelOfControl: "not_controllable" }),
    set: answer(),
    clear: answer(),
    onChange: event(),
  });

  // Only what is missing: WebKit's own version always wins.
  const fill = (target, members) => {
    if (!target) return;
    for (const [name, value] of Object.entries(members)) {
      try {
        if (target[name] === undefined) Object.defineProperty(target, name, { value, configurable: true, enumerable: true, writable: true });
      } catch (error) {
        console.warn(`[Astrolabe] could not add ${name}: ${error}`);
      }
    }
  };

  // WebKit makes a namespace object again once nothing holds it, without what
  // was added to it.
  globalThis.__astrolabeKept = [api, api.storage, api.webNavigation, api.webRequest, api.runtime];

  fill(api, {
    notifications: {
      create: answer(""),
      update: answer(false),
      clear: answer(false),
      getAll: answer({}),
      getPermissionLevel: answer("denied"),
      onClicked: event(),
      onClosed: event(),
      onButtonClicked: event(),
      onPermissionLevelChanged: event(),
    },
    idle: { queryState: answer("active"), setDetectionInterval() {}, getAutoLockDelay: answer(0), onStateChanged: event() },
    management: {
      getSelf: answer({ id: api.runtime?.id, enabled: true, installType: "normal", type: "extension" }),
      getAll: answer([]),
      get: refuse("management.get"),
      onInstalled: event(),
      onUninstalled: event(),
      onEnabled: event(),
      onDisabled: event(),
    },
    downloads: { download: refuse("downloads.download"), search: answer([]), onCreated: event(), onChanged: event(), onErased: event() },
    privacy: {
      services: {
        passwordSavingEnabled: setting(),
        autofillEnabled: setting(),
        autofillAddressEnabled: setting(),
        autofillCreditCardEnabled: setting(),
      },
      network: {},
      websites: {},
    },
  });
  fill(api.storage, { managed: { get: answer({}), getBytesInUse: answer(0), onChanged: event() } });
  fill(api.webNavigation, {
    onCreatedNavigationTarget: event(),
    onHistoryStateUpdated: event(),
    onReferenceFragmentUpdated: event(),
    onTabReplaced: event(),
  });
  fill(api.webRequest, { onAuthRequired: event(), onBeforeRedirect: event() });
  fill(api.runtime, { onSuspend: event(), onUpdateAvailable: event(), onMessageExternal: event(), onConnectExternal: event() });

  // The background script was written for a service worker and runs in a page.
  if (location.pathname === "/astrolabe-background.html") {
    fill(globalThis, {
      clients: { matchAll: answer([]), get: answer(undefined), claim: answer(), openWindow: refuse("clients.openWindow") },
      skipWaiting: answer(),
    });
  }
})();
