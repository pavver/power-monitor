// Drives server/admin in headless Chromium against a fake JSON API.
// Usage: PLAYWRIGHT_CORE=/path/to/playwright-core node server/admin/ui-check.js <out-dir>
const { chromium } = require(process.env.PLAYWRIGHT_CORE || "playwright-core");
const fs = require("fs");
const path = require("path");

const DIST = path.resolve(__dirname, "dist");
// A screen name the server takes (server/src/admin.rs is_view): any screen of any panel.
const IS_VIEW = /^[A-Za-z0-9_-]{1,64}$/;
const PRESET_FIELDS = ["wifi_ssid", "wifi_password", "bot_token", "bot_chat_id", "bot_thread_id", "page_password", "time_zone",
  "mqtt_enabled", "mqtt_host", "mqtt_port", "mqtt_user", "mqtt_password", "bms_address", "bms_name"];
const OUT = process.argv[2] || "/tmp/admin-screenshots";

const exe = fs.readdirSync(path.join(process.env.HOME, ".cache/ms-playwright/chromium_headless_shell-1228"))
  .filter(d => d.startsWith("chrome"))
  .map(d => path.join(process.env.HOME, ".cache/ms-playwright/chromium_headless_shell-1228", d, "chrome-headless-shell"))[0];

function createMockServer() {
  return {
    isLoggedIn: false,
    captchaCounter: 0,
    payloads: [],
    featuresAsked: [],
    journalAsked: [],
    failWaitingOnce: false,
    lastPostedView: null,
    viewPostCount: 0,
    devices: [
      {
        id: "0123456789abcdef",
        name: "Дім",
        version: "0.1.0",
        seen: 15,
        online: true,
        requested: false,
        waiting: false,
        status: "session",
        view: null,
      },
      {
        id: "fedcba9876543210",
        name: "Офіс",
        version: "0.2.0",
        setup: { ssid: "pm_5A3C91", password: "55555555" },
        seen: 320,
        online: false,
        requested: false,
        waiting: false,
        status: "alive",
        view: null,
      },
      {
        id: "1122334455667788",
        name: "Гараж",
        version: "0.1.5",
        seen: 7200,
        online: false,
        requested: false,
        waiting: false,
        status: "offline",
        view: null,
        pending_key: false,
        pending_since: 0,
      },
      {
        id: "445566778899aabb",
        name: "Дача",
        version: "0.1.0",
        seen: 60,
        online: false,
        requested: false,
        waiting: false,
        status: "alive",
        view: null,
        pending_key: true,
        pending_since: 50,
      },
    ],
  };
}

async function setupRoutes(page, state) {
  await page.route("**/*", async route => {
    const url = new URL(route.request().url());
    const method = route.request().method();
    const pathname = url.pathname;

    const fulfill = (status, contentType, body) =>
      route.fulfill({ status, contentType, body });

    const json = (status, data) =>
      route.fulfill({
        status,
        contentType: "application/json",
        body: JSON.stringify(data),
      });

    // Mock device panel page at /
    if (pathname === "/" || pathname === "/index.html") {
      const html = `<!DOCTYPE html>
<html lang="uk">
<head>
  <meta charset="utf-8">
  <title>Device Panel</title>
  <style>
    body {
      font-family: monospace;
      padding: 24px;
      background: #222;
      color: #eee;
    }
    .screen-indicator {
      font-size: 20px;
      font-weight: bold;
      color: #8CBF6E;
      margin-bottom: 16px;
    }
    button {
      padding: 8px 16px;
      margin-right: 8px;
      cursor: pointer;
    }
  </style>
</head>
<body>
  <h2>Панель керування пристроєм</h2>
  <div class="screen-indicator">Екран: <span id="current-view">login</span></div>
  <div>
    <button id="btn-login" onclick="show('login')">Вхід</button>
    <button id="btn-wifi" onclick="show('wifi')">Wi-Fi</button>
    <button id="btn-dashboard" onclick="show('dashboard')">Панель</button>
    <button id="btn-bms" onclick="show('bms')">BMS</button>
    <button id="btn-text" onclick="show('text')">Шаблон</button>
  </div>
  <script>
    window.recordedViews = ["login"];
    function show(name) {
      window.recordedViews.push(name);
      const el = document.getElementById("current-view");
      if (el) el.textContent = name;
    }
  </script>
</body>
</html>`;
      return fulfill(200, "text/html; charset=utf-8", html);
    }

    // Static assets from DIST
    if (pathname === "/admin" || pathname === "/admin/" || pathname === "/admin/index.html") {
      return fulfill(200, "text/html; charset=utf-8", fs.readFileSync(path.join(DIST, "index.html")));
    }
    if (pathname === "/admin/admin.js") {
      return fulfill(200, "application/javascript", fs.readFileSync(path.join(DIST, "admin.js")));
    }
    if (pathname === "/admin/admin_bg.wasm" || pathname === "/admin/admin.wasm") {
      return fulfill(200, "application/wasm", fs.readFileSync(path.join(DIST, "admin_bg.wasm")));
    }
    if (pathname === "/admin/admin.css") {
      return fulfill(200, "text/css; charset=utf-8", fs.readFileSync(path.join(DIST, "admin.css")));
    }
    if (pathname === "/admin/assets/fonts/CascadiaCode.ttf") {
      return fulfill(200, "font/ttf", fs.readFileSync(path.join(DIST, "assets/fonts/CascadiaCode.ttf")));
    }
    if (pathname === "/admin/assets/fonts/CascadiaCode-OFL.txt") {
      return fulfill(200, "text/plain; charset=utf-8", fs.readFileSync(path.join(DIST, "assets/fonts/CascadiaCode-OFL.txt")));
    }

    if (pathname === "/admin/assets/altcha/altcha.min.js") {
      return fulfill(200, "application/javascript", fs.readFileSync(path.join(DIST, "assets/altcha/altcha.min.js")));
    }

    // JSON API routes
    // A real challenge, cheap to solve: the widget in the page does the work.
    if (pathname === "/admin/api/captcha" && method === "GET") {
      state.captchaCounter++;
      const hex = () => require("crypto").randomBytes(16).toString("hex");
      return json(200, { parameters: { algorithm: "PBKDF2/SHA-256", cost: 1, keyLength: 32, keyPrefix: "0", nonce: hex(), salt: hex() } });
    }

    if (pathname === "/admin/login" && method === "POST") {
      const postData = route.request().postData() || "";
      const params = new URLSearchParams(postData);
      const password = params.get("password");
      // Solved by the widget: a key with the asked prefix, for a challenge of this server.
      let solved = null;
      try { solved = JSON.parse(Buffer.from(params.get("altcha") || "", "base64").toString()); } catch (e) {}
      state.payloads.push(solved);
      if (!solved || !solved.solution || !String(solved.solution.derivedKey).startsWith("0") || !solved.challenge.parameters.nonce) {
        return json(403, { field: "captcha", error: "Перевірка браузера не пройшла. Спробуйте ще раз." });
      }
      if (password !== "admin123") {
        return json(403, {
          field: "password",
          error: "Невірний пароль.",
        });
      }
      state.isLoggedIn = true;
      return json(200, {});
    }

    if (pathname === "/admin/api/features" && method === "GET") {
      if (!state.isLoggedIn) return json(401, { login: true });
      const catalog = [
        { id: "telegram", title: "Telegram-бот", group: null },
        { id: "mqtt", title: "MQTT (Home Assistant)", group: null },
        { id: "remote", title: "Віддалена підтримка", group: null },
        { id: "bms-jk", title: "JK BMS (Bluetooth)", group: { id: "bms", title: "BMS" } },
      ];
      const asked = url.searchParams.get("list");
      const list = asked === null ? catalog.map(f => f.id) : asked.split(",").filter(Boolean);
      const unknown = list.find(id => !catalog.some(f => f.id === id));
      if (unknown) return json(200, { features: catalog, list: null, error: `Невідома фіча «${unknown}»`, budget: null });
      state.featuresAsked.push(list.join(","));
      return json(200, { features: catalog, list: list.join(","), error: null, budget: null });
    }

    if (pathname === "/admin/api/build-token" && method === "GET") {
      return state.isLoggedIn ? json(200, { token: "b".repeat(48) }) : json(401, { login: true });
    }

    const journal = pathname.match(/^\/admin\/api\/devices\/([0-9a-f]+)\/journal$/);
    if (journal && method === "GET") {
      if (!state.isLoggedIn) return json(401, { login: true });
      state.journalAsked.push(journal[1]);
      const now = 1766412000;
      return json(200, journal[1] === state.devices[0].id ? [
        { text: "запуск: Panic\nпадіння: {\"backtrace\":\"0x400d1234 0x400d5678\",\"details\":\"\",\"free_heap\":41234,\"reason\":\"LoadProhibited\",\"task\":\"remote\",\"uptime_s\":97745}", first: now, last: now + 7200 },
        { text: "запуск: PowerOn", first: now - 86400, last: now - 3600 },
      ] : []);
    }

    const labelling = pathname.match(/^\/admin\/devices\/([0-9a-f]+)\/label$/);
    if (labelling && method === "POST") {
      const device = state.devices.find(d => d.id === labelling[1]);
      if (!device) return json(404, { error: "Немає такого пристрою" });
      const form = new URLSearchParams(route.request().postData() || "");
      device.label = form.get("label") || "";
      device.note = form.get("note") || "";
      return json(200, { ok: true });
    }

    const rebuild = pathname.match(/^\/admin\/devices\/([0-9a-f]+)\/build$/);
    if (rebuild && method === "POST") {
      const device = state.devices.find(d => d.id === rebuild[1] && d.build);
      if (!device) return json(404, { error: "Немає такого доданого пристрою" });
      const form = new URLSearchParams(route.request().postData() || "");
      state.rebuilt = Object.fromEntries(form);
      const env = device.build.env.slice(0, 3);
      if (form.get("divider_top_ohm")) env.push(["DIVIDER_TOP_OHM", form.get("divider_top_ohm")], ["DIVIDER_BOTTOM_OHM", form.get("divider_bottom_ohm")]);
      if (form.get("mains2") === "1") env.push(["MAINS2", "1"]);
      for (const name of ["pack_chemistry", "pack_cells", "pin_mains1", "pin_mains2", "pin_battery"]) if (form.get(name)) env.push([name.toUpperCase(), form.get(name)]);
      for (const name of PRESET_FIELDS) if (form.get(name)) env.push([name.toUpperCase(), form.get(name)]);
      device.build = { env, command: env.map(([k, v]) => `${k}=${v}`).join(" ") + " ./flash.sh --image" };
      return json(200, { id: device.id });
    }

    if (pathname === "/admin/devices" && method === "POST") {
      if (!state.isLoggedIn) {
        return json(401, { login: true });
      }
      const form = new URLSearchParams(route.request().postData() || "");
      const [top, bottom] = [form.get("divider_top_ohm") || "", form.get("divider_bottom_ohm") || ""];
      if ((top === "") !== (bottom === "")) {
        return json(400, { error: "задайте обидва: DIVIDER_TOP_OHM і DIVIDER_BOTTOM_OHM" });
      }
      const id = "a1b2c3d4e5f60718";
      const env = [["REMOTE_SERVER", "https://iot.example.com"], ["DEVICE_ID", id], ["DEVICE_SECRET", "0f".repeat(16)]];
      if (top) env.push(["DIVIDER_TOP_OHM", top], ["DIVIDER_BOTTOM_OHM", bottom]);
      if (form.get("mains2") === "1") env.push(["MAINS2", "1"]);
      state.addedPreset = PRESET_FIELDS.filter(name => form.has(name)).map(name => [name, form.get(name)]);
      state.addedFeatures = form.get("features");
      for (const [name, value] of state.addedPreset) if (value) env.push([name.toUpperCase(), value]);
      state.devices.push({
        id, name: "", label: form.get("label") || "", note: form.get("note") || "", version: "", seen: 0, online: false, requested: false,
        waiting: true, status: "offline", view: null, pending_key: false, pending_since: 0,
        build: { env, command: env.map(([k, v]) => `${k}=${v}`).join(" ") + " ./flash.sh --image" },
      });
      return json(200, { id });
    }

    if (pathname === "/admin/api/devices" && method === "GET") {
      if (!state.isLoggedIn) {
        return json(401, { login: true });
      }
      return json(200, state.devices);
    }

    const waitMatch = pathname.match(/^\/admin\/devices\/([^/]+)\/waiting$/);
    if (waitMatch && method === "POST") {
      if (!state.isLoggedIn) return json(401, { login: true });
      const devId = waitMatch[1];
      if (state.failWaitingOnce) {
        state.failWaitingOnce = false;
        return json(500, { error: "Не вдалося зберегти налаштування" });
      }
      const postData = route.request().postData() || "";
      const params = new URLSearchParams(postData);
      const on = params.get("on") === "1";
      const dev = state.devices.find(d => d.id === devId);
      if (dev) dev.waiting = on;
      return json(200, {});
    }

    const openMatch = pathname.match(/^\/admin\/devices\/([^/]+)\/open$/);
    if (openMatch && method === "POST") {
      if (!state.isLoggedIn) return json(401, { login: true });
      const devId = openMatch[1];
      const dev = state.devices.find(d => d.id === devId);
      if (dev) {
        if (!dev.online) dev.requested = true;
        return json(200, { online: dev.online });
      }
      return json(404, { error: "Такого пристрою вже немає." });
    }

    const viewMatch = pathname.match(/^\/admin\/devices\/([^/]+)\/view$/);
    if (viewMatch && method === "POST") {
      if (!state.isLoggedIn) return json(401, { login: true });
      const devId = viewMatch[1];
      const postData = route.request().postData() || "";
      const params = new URLSearchParams(postData);
      const view = params.get("view");
      state.lastPostedView = { devId, view };
      state.viewPostCount++;
      if (!IS_VIEW.test(view)) return route.fulfill({ status: 400, body: "" });
      const dev = state.devices.find(d => d.id === devId);
      if (dev) dev.view = view;
      return json(200, {});
    }

    const endMatch = pathname.match(/^\/admin\/devices\/([^/]+)\/end$/);
    if (endMatch && method === "POST") {
      if (!state.isLoggedIn) return json(401, { login: true });
      const devId = endMatch[1];
      const dev = state.devices.find(d => d.id === devId);
      if (dev) {
        dev.online = false;
        dev.requested = false;
        dev.status = "alive";
      }
      return json(200, {});
    }

    const forgetMatch = pathname.match(/^\/admin\/devices\/([^/]+)\/forget$/);
    if (forgetMatch && method === "POST") {
      if (!state.isLoggedIn) return json(401, { login: true });
      const devId = forgetMatch[1];
      state.devices = state.devices.filter(d => d.id !== devId);
      return json(200, {});
    }

    const acceptMatch = pathname.match(/^\/admin\/devices\/([^/]+)\/accept-key$/);
    if (acceptMatch && method === "POST") {
      if (!state.isLoggedIn) return json(401, { login: true });
      const devId = acceptMatch[1];
      const dev = state.devices.find(d => d.id === devId);
      if (dev) {
        dev.pending_key = false;
        dev.pending_since = 0;
      }
      return json(200, {});
    }

    const rejectMatch = pathname.match(/^\/admin\/devices\/([^/]+)\/reject-key$/);
    if (rejectMatch && method === "POST") {
      if (!state.isLoggedIn) return json(401, { login: true });
      const devId = rejectMatch[1];
      const dev = state.devices.find(d => d.id === devId);
      if (dev) {
        dev.pending_key = false;
        dev.pending_since = 0;
      }
      return json(200, {});
    }

    return route.fulfill({ status: 404, body: "Not found" });
  });
}

async function run() {
  fs.mkdirSync(OUT, { recursive: true });
  const browser = await chromium.launch({ executablePath: exe });
  const context = await browser.newContext({
    viewport: { width: 1024, height: 768 },
    deviceScaleFactor: 2,
  });
  const page = await context.newPage();

  const errors = [];
  page.on("pageerror", err => {
    errors.push(err.message);
    console.error("PAGE ERROR:", err);
  });

  const state = createMockServer();
  await setupRoutes(page, state);

  console.log("1. Navigating to /admin...");
  await page.goto("http://localhost:8080/admin");

  // Wait for login form to load
  await page.waitForSelector(".admin-card");
  await page.waitForSelector("input[type=password]");
  await page.screenshot({ path: path.join(OUT, "01-login-initial.png") });

  if ((await page.$$("input.op-field-input")).length !== 1) throw new Error("the login asks for more than the password");

  console.log("2. Submitting a wrong password...");
  await page.fill("input[type=password]", "wrong");
  const loginBtn = await page.waitForSelector("button:has-text('Увійти')");
  await loginBtn.click();

  // Verify error banner appears
  await page.waitForSelector(".op-banner");
  const bannerText = await page.$eval(".op-banner", el => el.textContent);
  if (!bannerText.includes("Невірний пароль")) {
    throw new Error(`Expected password error, got: ${bannerText}`);
  }
  await page.screenshot({ path: path.join(OUT, "02-login-password-error.png") });

  console.log("3. Logging in: the widget solves a fresh challenge...");
  await page.fill("input[type=password]", "admin123");
  const started = Date.now();
  await loginBtn.click();

  // Wait for devices list to load: 4 devices with session, alive, offline, and alarm (pending key)
  await page.waitForSelector(".admin-dev-card");
  await page.waitForFunction(() => document.querySelectorAll(".admin-dev-card").length === 4);
  console.log(`   logged in after ${Date.now() - started} ms`);
  const [wrongTry, rightTry] = state.payloads;
  if (state.payloads.length !== 2 || !wrongTry || !rightTry || wrongTry.challenge.parameters.nonce === rightTry.challenge.parameters.nonce) {
    throw new Error(`each login should solve its own challenge: ${JSON.stringify(state.payloads)}`);
  }

  // Check badges for each status
  const badges = await page.$$eval(".admin-devhead-badges .op-badge", els => els.map(e => e.textContent.trim()));
  console.log("Detected badges:", badges);
  if (!badges.some(b => b.includes("з'єднано"))) {
    throw new Error("Missing 'з'єднано' status badge");
  }
  if (!badges.some(b => b.includes("на зв'язку"))) {
    throw new Error("Missing 'на зв'язку' status badge");
  }
  if (!badges.some(b => b.includes("не на зв'язку"))) {
    throw new Error("Missing 'не на зв'язку' status badge");
  }
  if (!badges.some(b => b.includes("новий ключ"))) {
    throw new Error("Missing 'новий ключ' status badge");
  }

  // Check pending key alarm banner in the device card
  const cardsBefore = await page.$$(".admin-dev-card");
  const alarmCardBannerTitle = await cardsBefore[3].$eval(".op-banner-title", el => el.textContent);
  if (!alarmCardBannerTitle.includes("Пристрій змінив секретний ключ")) {
    throw new Error(`Expected banner title, got: ${alarmCardBannerTitle}`);
  }
  const alarmCardBannerText = await cardsBefore[3].$eval(".op-banner-text", el => el.textContent);
  if (!alarmCardBannerText.includes("Якщо ви не перепрошивали пристрій")) {
    throw new Error(`Expected warning text, got: ${alarmCardBannerText}`);
  }

  // Select device with pending key and verify alarm status on the device panel
  console.log("Testing pending key device view and accept key flow...");
  await cardsBefore[3].click();
  await page.waitForSelector(".admin-panel-container .op-banner");
  const panelBannerTitle = await page.$eval(".admin-panel-container .op-banner-title", el => el.textContent);
  if (!panelBannerTitle.includes("Пристрій змінив секретний ключ")) {
    throw new Error(`Expected panel banner title, got: ${panelBannerTitle}`);
  }

  await page.screenshot({ path: path.join(OUT, "02-key-alarm.png") });

  // Accept key via dialog
  const acceptBtn = await page.waitForSelector(".admin-panel-container button:has-text('Прийняти ключ')");
  await acceptBtn.click();
  await page.waitForSelector(".op-dialog");
  const acceptConfirmBtn = await page.waitForSelector(".op-dialog-actions button:has-text('Прийняти ключ')");
  await acceptConfirmBtn.click();
  await page.waitForSelector(".op-dialog", { state: "detached" });

  // Key is accepted; pending_key is cleared
  await page.waitForFunction(() => {
    const card = document.querySelectorAll(".admin-dev-card")[3];
    return card && !card.textContent.includes("новий ключ") && !card.textContent.includes("Пристрій змінив секретний ключ");
  });

  await page.screenshot({ path: path.join(OUT, "03-devices-light-wide.png") });

  console.log("4. Toggling theme to dark mode...");
  const themeToggle = await page.waitForSelector("button.op-theme-toggle");
  await themeToggle.click();
  await page.waitForTimeout(300);
  await page.screenshot({ path: path.join(OUT, "04-devices-dark-wide.png") });

  console.log("5. Testing narrow viewport...");
  await page.setViewportSize({ width: 440, height: 900 });
  await page.waitForTimeout(300);
  await page.screenshot({ path: path.join(OUT, "05-devices-dark-narrow.png") });

  // Restore wide viewport
  await page.setViewportSize({ width: 1024, height: 768 });
  await page.waitForTimeout(300);

  console.log("6. Selecting non-online device ('Офіс', status: alive)...");
  const devCards = await page.$$(".admin-dev-card");
  // devCards[1] is 'Офіс'
  await devCards[1].click();

  // Verify empty state appears on the right
  await page.waitForSelector(".admin-waiting-area .op-empty");
  const emptyStateText = await page.$eval(".admin-waiting-area .op-empty", el => el.textContent);
  if (!emptyStateText.includes("Сесію запитано") || !emptyStateText.includes("Чекаю пристрій")) {
    throw new Error(`Expected waiting empty state, got: ${emptyStateText}`);
  }
  // Verify 'запитано' badge appears on device 2
  await page.waitForFunction(() => {
    const text = document.querySelectorAll(".admin-dev-card")[1].textContent;
    return text.includes("запитано");
  });
  await page.screenshot({ path: path.join(OUT, "06-device-not-online-empty-state.png") });
  const setupText = await page.evaluate(() => document.body.textContent);
  if (!setupText.includes("Точка доступу pm_5A3C91") || !setupText.includes("пароль 55555555")) {
    throw new Error("Expected the device's setup network and its default password");
  }

  console.log("6b. Cancelling the request...");
  const cancel = await devCards[1].$("button:has-text('Скасувати запит')");
  if (!cancel) throw new Error("No 'Скасувати запит' on a requested device");
  await cancel.click();
  await page.waitForFunction(() => {
    const card = document.querySelectorAll(".admin-dev-card")[1];
    return !card.textContent.includes("запитано") && !card.textContent.includes("Скасувати запит");
  });
  if (state.devices[1].requested) throw new Error("The server still has the request");
  await page.waitForSelector(".admin-waiting-area .op-empty");
  const afterCancel = await page.$eval(".admin-waiting-area .op-empty", el => el.textContent);
  if (!afterCancel.includes("Оберіть пристрій")) throw new Error(`Expected the device let go, got: ${afterCancel}`);
  await page.screenshot({ path: path.join(OUT, "06b-request-cancelled.png") });

  console.log("7. Selecting online device ('Дім', status: session)...");
  // devCards[0] is 'Дім'
  await devCards[0].click();

  // Verify iframe is shown
  await page.waitForSelector("iframe.admin-iframe");
  const iframeHandle = await page.$("iframe.admin-iframe");
  const frame = await iframeHandle.contentFrame();
  await frame.waitForSelector("#current-view");
  const initialView = await frame.$eval("#current-view", el => el.textContent);
  if (initialView !== "login") {
    throw new Error(`Expected initial view 'login', got: ${initialView}`);
  }
  await page.screenshot({ path: path.join(OUT, "07-device-online-panel.png") });

  console.log("8. Testing view sync: Admin to Server (iframe clicks Wi-Fi)...");
  state.lastPostedView = null;
  state.viewPostCount = 0;
  await frame.click("#btn-wifi");

  // Verify show was called in iframe and view was posted to server
  await frame.waitForFunction(() => document.getElementById("current-view").textContent === "wifi");
  const postStart = Date.now();
  while (!state.lastPostedView && Date.now() - postStart < 5000) {
    await page.waitForTimeout(50);
  }
  if (!state.lastPostedView) {
    throw new Error("Timed out waiting for view POST from iframe wrapper");
  }
  if (state.lastPostedView.view !== "wifi" || state.lastPostedView.devId !== "0123456789abcdef") {
    throw new Error(`Unexpected posted view: ${JSON.stringify(state.lastPostedView)}`);
  }
  console.log("View posted to server successfully:", state.lastPostedView);

  console.log("8b. Any screen is shared, an editor too, and stays open...");
  await frame.click("#btn-text");
  await page.waitForTimeout(4500);
  const keptView = await frame.$eval("#current-view", el => el.textContent);
  if (keptView !== "text" || state.devices[0].view !== "text") {
    throw new Error(`Expected 'text' shared and open, got panel '${keptView}', server '${state.devices[0].view}'`);
  }

  console.log("9. Testing view sync: Server to Admin without echo (server switches to 'bms')...");
  state.lastPostedView = null;
  const postCountBefore = state.viewPostCount;
  // Change device 1 view on server
  state.devices[0].view = "bms";

  // Wait for polled update in iframe
  await frame.waitForFunction(() => document.getElementById("current-view").textContent === "bms", null, { timeout: 6000 });
  // Ensure no extra POST was triggered (no echo)
  if (state.viewPostCount !== postCountBefore) {
    throw new Error("Server-to-admin view sync echoed back to server!");
  }
  await page.screenshot({ path: path.join(OUT, "08-view-sync-bms.png") });

  console.log("10. Testing narrow viewport with panel active...");
  await page.setViewportSize({ width: 440, height: 900 });
  await page.waitForTimeout(300);
  await page.screenshot({ path: path.join(OUT, "09-panel-narrow.png") });

  // Restore wide viewport
  await page.setViewportSize({ width: 1024, height: 768 });
  await page.waitForTimeout(300);

  console.log("11. Toggling 'Чекаю пристрій' switch (success)...");
  const switches = await page.$$("button.op-switch");
  await switches[0].click();
  await page.waitForFunction(() => document.querySelectorAll("button.op-switch")[0].getAttribute("aria-checked") === "true", null, { timeout: 5000 });
  await page.screenshot({ path: path.join(OUT, "10-waiting-on.png") });

  console.log("12. Toggling 'Чекаю пристрій' switch (simulated error)...");
  state.failWaitingOnce = true;
  await switches[1].click();
  await page.waitForSelector(".admin-card-msg .op-banner", { timeout: 5000 });
  await page.screenshot({ path: path.join(OUT, "11-waiting-error.png") });

  console.log("13. Ending session on device 1 ('Дім')...");
  const endBtn = await page.waitForSelector("button:has-text('Завершити сесію')");
  await endBtn.click();

  // Verify empty state appears after session ends
  await page.waitForSelector(".admin-waiting-area .op-empty", { timeout: 5000 });
  await page.screenshot({ path: path.join(OUT, "12-session-ended.png") });

  console.log("14. Opening forget dialog for device 2 ('Офіс')...");
  const forgetButtons = await page.$$("button:has-text('Забути')");
  await forgetButtons[1].click();

  await page.waitForSelector(".op-dialog", { timeout: 5000 });
  const dialogMsg = await page.$eval(".op-dialog-message", el => el.textContent);
  if (!dialogMsg.includes("«Офіс» зникне зі списку")) {
    throw new Error(`Unexpected dialog message: ${dialogMsg}`);
  }
  await page.screenshot({ path: path.join(OUT, "13-forget-dialog.png") });

  console.log("15. Confirming forget in dialog...");
  const confirmBtn = await page.waitForSelector(".op-dialog-actions button.op-danger:has-text('Забути')");
  await confirmBtn.click();
  await page.waitForSelector(".op-dialog", { state: "detached" });

  // Wait for dialog to close and list to have 3 devices
  await page.waitForFunction(() => document.querySelectorAll(".admin-dev-card").length === 3, null, { timeout: 5000 });
  await page.screenshot({ path: path.join(OUT, "14-three-devices-left.png") });

  console.log("15b. Adding a device by hand...");
  await (await page.waitForSelector("button:has-text('Додати пристрій')")).click();
  await page.waitForSelector(".admin-add .op-field-input");
  const fields = await page.$$(".admin-add input.op-field-input");
  await fields[0].fill("Дача");
  await fields[1].fill("Щиток у гаражі");
  await fields[2].fill("268600");
  await (await page.waitForSelector(".admin-add button:has-text('Додати')")).click();
  await page.waitForSelector(".admin-add .op-banner:has-text('DIVIDER_TOP_OHM')");
  await page.screenshot({ path: path.join(OUT, "15b-add-half-divider.png") });
  await fields[3].fill("10000");
  await page.click(".admin-add [role=switch][aria-label='Мережа 2']");
  // Every feature is on until one is switched off: without Telegram.
  await page.waitForSelector(".admin-add [role=switch][aria-label='Telegram-бот'][aria-checked=true]");
  await page.click(".admin-add [role=switch][aria-label='Telegram-бот']");
  await page.waitForSelector(".admin-add [role=switch][aria-label='Telegram-бот'][aria-checked=false]");
  await page.waitForSelector(".admin-add .op-banner:has-text('ще не виміряно')");
  await page.screenshot({ path: path.join(OUT, "15b-add-features.png") });
  await page.click(".admin-add .op-collapse-head:has-text('Налаштування для монтажника')");
  await page.locator(".admin-add .op-collapse-panel input.op-field-input").first().waitFor({ state: "visible" });
  const preset = page.locator(".admin-add .op-collapse-panel input.op-field-input");
  await preset.nth(0).fill("Home");
  await preset.nth(1).fill("12312312");
  if ((await preset.nth(1).getAttribute("type")) !== "password") throw new Error("the Wi-Fi password is shown as typed");
  await page.waitForTimeout(300); // the panel's open animation
  await page.locator(".admin-add .op-collapse").screenshot({ path: path.join(OUT, "15b-preset-fields.png") });
  await (await page.waitForSelector(".admin-add button:has-text('Додати')")).click();
  await page.waitForSelector(".admin-build .op-props", { timeout: 5000 });
  const buildText = await page.$eval(".admin-build", el => el.textContent);
  await page.waitForFunction(() => document.querySelector(".admin-build").textContent.includes("bbbbbbbb"), null, { timeout: 5000 });
  const sent = Object.fromEntries(state.addedPreset);
  if (sent.wifi_ssid !== "Home" || sent.wifi_password !== "12312312" || sent.mqtt_enabled !== "") {
    throw new Error(`the preset sent: ${JSON.stringify(state.addedPreset)}`);
  }
  if (state.addedFeatures !== "mqtt,remote,bms-jk") throw new Error(`the features sent: ${state.addedFeatures}`);
  if (state.addedPreset.length !== PRESET_FIELDS.length) throw new Error(`not every preset field was sent: ${JSON.stringify(state.addedPreset)}`);
  for (const needle of ["DEVICE_SECRET", "DIVIDER_BOTTOM_OHM", "WIFI_SSID", "Токен для flash.sh"]) {
    if (!buildText.includes(needle)) throw new Error(`build lacks ${needle}: ${buildText}`);
  }
  await page.screenshot({ path: path.join(OUT, "15c-added-device-build.png") });
  const added = page.locator(".admin-dev-card", { hasText: "Щиток у гаражі" });
  if ((await added.count()) !== 1) throw new Error("the added device's note is not on its card");

  console.log("15e. Changing the added device's build...");
  await added.locator("button:has-text('Змінити збірку')").click();
  await page.waitForSelector(".admin-add .admin-devhead-title:has-text('Збірка пристрою')");
  const rebuildFields = page.locator(".admin-add input.op-field-input");
  const shown = await rebuildFields.evaluateAll(inputs => inputs.map(i => i.value));
  // No label or note here: the divider first, then the preset, filled from the build.
  // The divider, the pack (none), the pins (none: the breadboard's), then the preset.
  if (shown[0] !== "268600" || shown[1] !== "10000" || shown.slice(2, 4).join() !== "," || shown.slice(4, 7).join() !== ",," || shown[7] !== "Home" || shown[8] !== "12312312") {
    throw new Error(`the form is not filled from the build: ${JSON.stringify(shown)}`);
  }
  await page.waitForTimeout(2500); // a refresh in between keeps what was typed
  await page.locator(".admin-add button:has-text('LiFePO4 16S')").click();
  await rebuildFields.nth(4).fill("13");
  await rebuildFields.nth(5).fill("35");
  await rebuildFields.nth(6).fill("36");
  await rebuildFields.nth(9).fill("123456789:AAHabcdefghijklmnopqrstuvwxyz0123");
  await rebuildFields.nth(10).fill("-5341119753");
  await page.waitForTimeout(300);
  await page.screenshot({ path: path.join(OUT, "15e-rebuild-form.png") });
  await page.locator(".admin-add button:has-text('Зберегти')").click();
  await page.waitForSelector(".admin-add .admin-devhead-title:has-text('Збірка пристрою')", { state: "detached", timeout: 5000 });
  const r = state.rebuilt || {};
  if (r.divider_top_ohm !== "268600" || r.mains2 !== "1" || r.wifi_ssid !== "Home" || r.bot_chat_id !== "-5341119753" || "label" in r
    || [r.pin_mains1, r.pin_mains2, r.pin_battery].join() !== "13,35,36" || [r.pack_chemistry, r.pack_cells].join() !== "lifepo4,16") {
    throw new Error(`the rebuild sent: ${JSON.stringify(r)}`);
  }
  if ((await page.locator(".admin-dev-card", { hasText: "Щиток у гаражі" }).count()) !== 1) throw new Error("the rebuild lost the note");
  // Changed again, the form shows the pins the build has now.
  await page.locator(".admin-dev-card", { hasText: "Щиток у гаражі" }).locator("button:has-text('Змінити збірку')").click();
  const again = await page.locator(".admin-add input.op-field-input").evaluateAll(inputs => inputs.map(i => i.value));
  if (again.slice(2, 7).join() !== "lifepo4,16,13,35,36") throw new Error(`the pack and pins are not filled from the build: ${JSON.stringify(again)}`);
  await page.locator(".admin-add button:has-text('Скасувати')").click();
  await (await page.waitForSelector("button:has-text('Додати пристрій')")).click();
  if ((await page.locator(".admin-add input.op-field-input").first().inputValue()) !== "") throw new Error("the add form kept the rebuild's values");
  await page.locator(".admin-add button:has-text('Скасувати')").click();

  console.log("15d. Labelling a device...");
  // A device out of a session: picking it would ask for one, and labelling must not.
  const first = page.locator(".admin-dev-card").filter({ hasNotText: "з'єднано" }).first();
  const requestedBefore = state.devices.filter(d => d.requested).length;
  await first.locator("button:has-text('Підписати')").click();
  const labelFields = page.locator(".admin-label-form input.op-field-input");
  await labelFields.nth(0).fill("Бабусина хата");
  await labelFields.nth(1).fill("Вхід 2 — котельня");
  await page.waitForTimeout(2500); // a refresh in between keeps what was typed
  await page.locator(".admin-label-form button:has-text('Зберегти')").click();
  await page.waitForSelector(".admin-devhead-title:has-text('Бабусина хата')", { timeout: 5000 });
  await page.waitForSelector(".admin-note:has-text('Вхід 2 — котельня')", { timeout: 5000 });
  await page.screenshot({ path: path.join(OUT, "15d-labelled.png") });
  if (state.devices.filter(d => d.requested).length !== requestedBefore) {
    throw new Error("Labelling a device asked for its session");
  }

  console.log("15f. A device's journal...");
  const journalCard = page.locator(".admin-dev-card").first();
  const journalId = state.devices[0].id;
  const requestedBeforeJournal = state.devices.filter(d => d.requested).length;
  await journalCard.locator("button:has-text('Журнал')").click();
  await page.waitForSelector(".admin-label-form .op-props", { timeout: 5000 });
  const journalText = await page.locator(".admin-label-form").innerText();
  if (!journalText.includes("LoadProhibited") || !journalText.includes("запуск: PowerOn") || !journalText.includes("–")) {
    throw new Error(`the journal does not show its entries: ${journalText}`);
  }
  if (journalText.indexOf("LoadProhibited") > journalText.indexOf("запуск: PowerOn")) {
    throw new Error("the journal is not newest first");
  }
  if (!state.journalAsked.includes(journalId)) throw new Error("the journal was not asked for");
  await page.screenshot({ path: path.join(OUT, "15f-journal.png") });
  await page.locator(".admin-label-form button:has-text('Закрити')").click();
  await page.waitForSelector(".admin-label-form", { state: "detached", timeout: 5000 });
  await page.locator(".admin-dev-card").nth(1).locator("button:has-text('Журнал')").click();
  await page.waitForSelector(".admin-label-form .op-empty", { timeout: 5000 });
  await page.screenshot({ path: path.join(OUT, "15f-journal-empty.png") });
  await page.locator(".admin-label-form button:has-text('Закрити')").click();
  if (state.devices.filter(d => d.requested).length !== requestedBeforeJournal) {
    throw new Error("Opening a journal asked for a session");
  }

  console.log("16. Forgetting all remaining devices to show empty state...");
  while ((await page.$$(".admin-dev-card button:has-text('Забути')")).length > 0) {
    const btn = await page.waitForSelector(".admin-dev-card button:has-text('Забути')");
    await btn.click();
    await page.waitForSelector(".op-dialog");
    const conf = await page.waitForSelector(".op-dialog-actions button.op-danger:has-text('Забути')");
    await conf.click();
    await page.waitForSelector(".op-dialog", { state: "detached" });
    await page.waitForTimeout(200);
  }

  // Wait for empty state in both panels
  await page.waitForSelector(".admin-devices-empty .op-empty", { timeout: 5000 });
  const emptyTitle = await page.$eval(".admin-devices-empty .op-empty-title", el => el.textContent);
  if (!emptyTitle.includes("Пристроїв ще немає")) {
    throw new Error(`Unexpected empty title: ${emptyTitle}`);
  }
  await page.screenshot({ path: path.join(OUT, "15-empty-state.png") });

  await browser.close();

  const passed = errors.length === 0;
  if (passed) {
    console.log("PASS admin-ui");
  } else {
    console.error("FAIL admin-ui", errors);
    process.exitCode = 1;
  }
}

run().catch(err => {
  console.error("FAIL admin-ui error:", err);
  process.exit(1);
});
