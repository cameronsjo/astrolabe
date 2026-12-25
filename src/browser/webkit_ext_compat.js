// Runs first in an extension's background page and popup (webkit_ext_compat.rs).
// WebKit lacks some Chrome APIs. An extension that adds a listener to one while
// it starts throws, and never finishes starting. This fills in the ones its
// manifest asks for. `idle` is real. The others are quiet: no event ever fires,
// and questions get the answer that means "not available".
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
  const refuse = (what) => (...args) => {
    const callback = args.at(-1);
    if (typeof callback !== "function") return Promise.reject(new Error(`${what} is not available in this browser`));
    queueMicrotask(() => callback());
  };
  const setting = () => ({
    get: answer({ value: false, levelOfControl: "not_controllable" }),
    set: answer(),
    clear: answer(),
    onChange: event(),
  });

  // The Mac's own idle time and lock state (webkit_ext_idle.rs). An extension
  // may lock itself on these, so when they can't be read the answer is "idle".
  const idle = () => {
    const listeners = new Set();
    let interval = 60;
    let last = "active";
    let timer;
    const state = async (seconds) => {
      try {
        const idleFor = await webkit.messageHandlers.astrolabeIdle.postMessage(null);
        if (!Number.isFinite(idleFor)) throw new Error("no number");
        if (idleFor < 0) return "locked";
        return idleFor >= seconds ? "idle" : "active";
      } catch (error) {
        console.warn(`[Astrolabe] could not read the idle time: ${error}`);
        return "idle";
      }
    };
    const check = async () => {
      const now = await state(interval);
      if (now === last) return;
      last = now;
      for (const listener of listeners) {
        try {
          listener(now);
        } catch (error) {
          console.error(error); // The others still have to hear of a lock.
        }
      }
    };
    return {
      queryState(seconds, callback) {
        const answered = state(seconds);
        if (typeof callback !== "function") return answered;
        answered.then(callback);
      },
      setDetectionInterval(seconds) {
        interval = seconds;
      },
      getAutoLockDelay: answer(0),
      onStateChanged: {
        addListener(listener) {
          // A password manager listens again after each unlock: tell it anew.
          if (!listeners.size) last = "active";
          listeners.add(listener);
          timer ??= setInterval(check, 5000);
        },
        removeListener(listener) {
          listeners.delete(listener);
          if (listeners.size) return;
          clearInterval(timer);
          timer = undefined;
        },
        hasListener: (listener) => listeners.has(listener),
        hasListeners: () => listeners.size > 0,
      },
    };
  };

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

  // Chrome shows these only to an extension that asks for them, and some decide
  // what to do by whether they are there.
  const asked = api.runtime?.getManifest?.().permissions ?? [];
  const wanted = (all) => Object.fromEntries(Object.entries(all).filter(([name]) => asked.includes(name)));
  fill(api, wanted({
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
    idle: idle(),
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
  }));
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
