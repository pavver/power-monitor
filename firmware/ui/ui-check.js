// Drives firmware/ui/index.html in headless Chromium against a fake device API.
// Usage: PLAYWRIGHT_CORE=/path/to/playwright-core node ui-check.js index.html out-dir
const { chromium } = require(process.env.PLAYWRIGHT_CORE || "playwright-core");
const fs = require("fs");
const path = require("path");

const PAGE = fs.readFileSync(process.argv[2], "utf8");
const OUT = process.argv[3];
const exe = fs.readdirSync(process.env.HOME + "/.cache/ms-playwright/chromium_headless_shell-1228")
  .filter(d => d.startsWith("chrome")).map(d => path.join(process.env.HOME, ".cache/ms-playwright/chromium_headless_shell-1228", d, "chrome-headless-shell"))[0];

const DEFAULT_TEMPLATES = [
  { name: "svitlo", text: "{mains1=on?{!mains2=off?Мережа увімкнена ✅}{mains2=off?Мережа 2 вимкнена ❗}}{mains1=off?Мережа вимкнена ❌}{!mains1?⚠️ Датчик мережі недоступний}{mains1_was?\n{mains1=on?⏱ Мережі не було {mains1_was}}{mains1=off?⏱ Мережа була {mains1_was}}}" },
  { name: "battery_icon", text: "{!battery_soc?{battery_voltage?🔋}{!battery_voltage?❔}}{battery_soc>=80?🔋}{battery_soc<80?{battery_soc>=50?🔋½}{battery_soc<50?{battery_soc>=20?🪫}{battery_soc<20?🪫‼️}}}" },
  { name: "battery", text: "{@battery_icon} {battery_soc?{battery_soc}% ({bms_energy?{bms_energy} кВт·год}{!bms_energy?{battery_voltage} В})}{!battery_soc?{battery_voltage?{battery_voltage} В}{!battery_voltage?⚠️ Дані батареї недоступні}}" },
  { name: "runtime", text: "{bms_runtime?\n⏳ Вистачить на ~{bms_runtime}}{bms_charge_time?\n⏳ До повного ~{bms_charge_time}}" },
  { name: "load", text: "{bms_current>0?📈 Заряджається: {bms_current} А ({bms_power} Вт)}{bms_current<0?📉 Розряджається: {bms_current} А ({bms_power} Вт)}{@runtime}" },
  { name: "update_time", text: "{time?🕒 Оновлено о {time}}" },
  { name: "status", text: "{device}: {@svitlo}\n\n{@battery}{bms_current?\n{@load}}{time?\n\n{@update_time}}" },
];

const DEFAULT_AUTOMATIONS = [
  {
    on: "change",
    sensor: "ip",
    if: [],
    do: "send",
    text: "🌐 {device}: нова адреса панелі http://{ip}/"
  }
];

const DEFAULT_STATUS_CONFIG = {
  every: 300,
  important: ["mains1", "mains2"],
  bottom: true
};

function device() {
  const d = {
    link: { state: "idle" }, stage: "wifi", setupAp: true, closed: false,
    remote: { id: "0123456789abcdef", enabled: false, server: null, phase: "off", next_in_s: null, last_contact_s: null, error: null },
    messagesSaved: [],
    mains2: null,
    inverter: { model: "Deye (3 фази)", link: "connecting", error: null, reading: null },
    mqtt: { enabled: false, host: "homeassistant.local", port: 1883, user: "mqttuser", password_set: true },
    mqttSaved: [],
    texts: {
      values: [
        "device", "mains1", "mains2", "mains1_was", "ip", "battery_voltage",
        "battery_soc", "bms_voltage", "bms_energy", "bms_current", "bms_power", "bms_runtime", "bms_charge_time",
        "time", "date"
      ],
      templates: JSON.parse(JSON.stringify(DEFAULT_TEMPLATES)),
      automations: JSON.parse(JSON.stringify(DEFAULT_AUTOMATIONS)),
      status: { ...DEFAULT_STATUS_CONFIG },
      max_templates: 32,
      max_automations: 16
    },
    clock: {
      tz: "EET-2EEST,M3.5.0/3,M10.5.0/4",
      time: "14:30",
      date: "20.11.2026"
    },
    state() {
      return {
        stage: this.stage, link: this.link, setup_ap: this.setupAp ? { ssid: "PowerMonitor-Setup", portal: "http://192.168.71.1/" } : null, power: { present: true, lasted: "5 хв" },
        telegram: "бот не налаштовано", chat_id: this.chatId ?? null, bot_built_in: this.botBuiltIn ?? null, pending: 0, password_set: false,
        messages: { device_name: "Дім" },
        firmware: { version: "0.1.0", built: "", slot: "ota_0" },
        remote: this.remote,
        mains2: this.mains2,
        mqtt: this.mqtt.enabled ? "підключено до " + this.mqtt.host : "вимкнено",
        ...(this.features ? { features: this.features } : {}),
      };
    },
  };
  return d;
}

function route(page, dev) {
  return page.route("**/*", async route => {
    const url = new URL(route.request().url());
    (dev.asked ??= []).push(url.pathname);
    const json = body => route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify(body) });
    if (url.pathname === "/") return route.fulfill({ status: 200, contentType: "text/html", body: PAGE });
    if (url.pathname === "/operator-mono.woff") return route.fulfill({ status: 200, contentType: "font/woff", body: fs.readFileSync(path.join(path.dirname(process.argv[2]), "operator-mono.woff")) });
    if (url.pathname === "/api/state") {
      // Answers what the device knew when asked, late: like a slow link.
      const answer = dev.state();
      if (dev.slowState) await new Promise(r => setTimeout(r, dev.slowState));
      return json(answer);
    }
    if (url.pathname === "/api/networks") return json([{ ssid: "Home", rssi: -50, secure: true }, { ssid: "Cafe", rssi: -80, secure: false }]);
    if (url.pathname === "/api/wifi") {
      const form = new URLSearchParams(route.request().postData());
      dev.link = { state: "connecting", ssid: form.get("ssid") };
      setTimeout(() => {
        dev.link = form.get("password") === "right"
          ? { state: "connected", ssid: form.get("ssid"), ip: "192.168.1.50" }
          : { state: "failed", ssid: form.get("ssid"), reason: "не вдалося підключитися — неправильний пароль або мережа відхилила підключення" };
        if (dev.link.state === "connected") dev.stage = "bot";
      }, 3000);
      return json("connecting");
    }
    if (url.pathname === "/api/setup/close") { dev.closed = true; return json("closing"); }
    if (url.pathname === "/api/bot/check") return json({ username: "svitlo_bot" });
    if (url.pathname === "/api/bot/chats") return json([
      { id: -500, thread_id: 7, title: "Будинок › Світло" },
      { id: 42, thread_id: null, title: "Олена" },
    ]);
    if (url.pathname === "/api/bms") {
      if (route.request().method() === "POST") {
        dev.bmsSaved = Object.fromEntries(new URLSearchParams(route.request().postData()));
        dev.bms.battery = { name: dev.bmsSaved.name || dev.bmsSaved.serial, address: dev.bmsSaved.address };
        dev.bms.link = "connected";
        dev.bms.reading = BMS_READING;
        return json("saved");
      }
      dev.bmsPolls++;
      return json(dev.bms);
    }
    if (url.pathname === "/api/inverter") return json(dev.inverter);
    if (url.pathname === "/api/bms/join") {
      dev.joinAsked = Object.fromEntries(new URLSearchParams(route.request().postData())).serial;
      dev.bms.joining = dev.joinAsked;
      setTimeout(() => { dev.bms.joining = null; dev.bms.joined = { ok: true, serial: dev.joinAsked }; }, 1500);
      return json("joining");
    }
    if (url.pathname === "/api/bms/scan") {
      dev.bms.scanning = true;
      setTimeout(() => {
        dev.bms.scanning = false;
        dev.bms.found = dev.scanFound || [{ name: "JK-B2A24S", address: "C8:47:8C:F2:7E:03", random: false, rssi: -60, likely: true }];
      }, 1500);
      return json("scanning");
    }
    if (url.pathname === "/api/mqtt") {
      if (route.request().method() === "POST") {
        const form = Object.fromEntries(new URLSearchParams(route.request().postData()));
        dev.mqttSaved.push(form);
        dev.mqtt = { enabled: form.enabled === "1", host: form.host || "homeassistant.local", port: Number(form.port || 1883), user: form.user,
          password_set: "password" in form ? form.password !== "" : dev.mqtt.password_set };
        return json("saved");
      }
      return json(dev.mqtt);
    }
    if (url.pathname === "/api/remote") {
      dev.remoteSaved = Object.fromEntries(new URLSearchParams(route.request().postData()));
      const on = dev.remoteSaved.enabled === "1";
      dev.remote = { ...dev.remote, enabled: on, server: dev.remoteSaved.server, phase: on ? "waiting" : "off", next_in_s: on ? 3540 : null };
      return json("saved");
    }
    if (url.pathname === "/api/remote/connect") { dev.remote = { ...dev.remote, phase: "session", next_in_s: null, last_contact_s: 0 }; return json("connecting"); }
    if (url.pathname === "/api/remote/end") { dev.remote = { ...dev.remote, phase: "waiting", next_in_s: 3600 }; dev.remoteEnded = true; return json("ended"); }
    if (url.pathname === "/api/wifi/saved") {
      // Answered only to the support server's relay.
      if (!dev.relayed) return route.fulfill({ status: 400, contentType: "application/json", body: JSON.stringify({ error: "Видно лише через віддалену підтримку." }) });
      return json({ ssid: "Home", password: "secret 123" });
    }
    if (url.pathname === "/api/bot/forget") { dev.chatId = dev.botBuiltIn; dev.botBuiltIn = null; dev.forgot = true; return json("forgotten"); }
    if (url.pathname === "/api/mains2") {
      // The restart is instant here: back at once with the new choice.
      dev.mains2Posted = route.request().postData();
      dev.mains2 = new URLSearchParams(dev.mains2Posted).get("on") === "1" ? { power: null } : null;
      return json("restarting");
    }
    if (url.pathname === "/api/divider") {
      if (route.request().method() === "POST") {
        // The device's own estimate, for the one pack this check sets.
        const form = dev.dividerSaved = Object.fromEntries(new URLSearchParams(route.request().postData()));
        const lfp = [[2500, 0], [3000, 10], [3200, 20], [3220, 30], [3250, 40], [3260, 50], [3270, 60], [3300, 70], [3320, 80], [3350, 90], [3400, 100]];
        const pack = form.chemistry ? { chemistry: form.chemistry, cells: Number(form.cells) } : null;
        dev.divider = { ...dev.divider, pack, soc: pack ? 50 : null, table: pack ? lfp.map(([mv, soc]) => [mv * pack.cells, soc]) : null };
        return json("saved");
      }
      return json(dev.divider || { divider: null, voltage_mv: null, noisy: false, spread_mv: null });
    }
    if (url.pathname === "/api/messages") {
      dev.messagesSaved.push({ field: url.searchParams.get("field"), value: route.request().postData() });
      if (url.searchParams.get("field") === "device_name") {
        dev.state().messages.device_name = route.request().postData();
      }
      return json("saved");
    }
    if (url.pathname === "/api/texts") return json(dev.texts);
    if (url.pathname === "/api/system") {
      dev.systemPolls = (dev.systemPolls || 0) + 1;
      return json({
        uptime_s: 93784, reset_reason: "Software", rssi: -61, pins: { mains1: 13, mains2: 35, battery: 36 }, inputs_low: [100, 0], window_samples: 100,
        cpu: dev.systemPolls > 1 ? [12.5, 3.25] : null,
        tasks: [
          { name: "IDLE0", core: 0, priority: 0, stack: 1536, stack_free_min: 904, cpu: 87.5 },
          { name: "notifier", core: null, priority: 5, stack: 12288, stack_free_min: 8236, cpu: 0.4 },
          { name: "ipc0", core: 0, priority: 24, stack: 1024, stack_free_min: 352, cpu: 0 },
          { name: "wifi", core: 0, priority: 23, stack: null, stack_free_min: 3760, cpu: 1.2 },
        ],
        ram: { total: 290000, free: 61216, free_min: 37728, largest_block: 43008 },
        nvs: { used: 4096, free: 8000, total: 16128, namespaces: 4 },
        flash: { chip: 4194304, slot: 1966080, app: 1632784 },
      });
    }
    if (url.pathname === "/api/values") {
      return json(Object.fromEntries(dev.texts.values.map(n => [n, n === "mains1" ? "on" : n === "battery_soc" ? "85" : n === "bms_energy" ? "4.28" : null])));
    }
    if (url.pathname === "/api/template") {
      const name = url.searchParams.get("name");
      const text = route.request().postData();
      if (text.includes("{nope}")) return route.fulfill({ status: 400, contentType: "application/json", body: JSON.stringify({ error: "невідома змінна" }) });
      const existing = dev.texts.templates.find(t => t.name === name);
      if (existing) existing.text = text;
      else dev.texts.templates.push({ name, text });
      dev.templateSaved = { name, text };
      return json("saved");
    }
    if (url.pathname === "/api/template/delete") {
      const name = url.searchParams.get("name");
      if (name === "battery_icon" || name === "svitlo") {
        return route.fulfill({ status: 400, contentType: "application/json", body: JSON.stringify({ error: "Шаблон «" + name + "» використовується в шаблоні" }) });
      }
      dev.texts.templates = dev.texts.templates.filter(t => t.name !== name);
      dev.templateDeleted = name;
      return json("deleted");
    }
    if (url.pathname === "/api/template/preview") {
      const template = route.request().postData();
      if (template.includes("{nope}")) return route.fulfill({ status: 400, contentType: "application/json", body: JSON.stringify({ error: "невідома змінна" }) });
      let rendered = template
        .replace(/\{device\}/g, dev.state().messages.device_name)
        .replace(/\{@svitlo\}/g, "Мережа увімкнена ✅")
        .replace(/\{@battery_icon\}/g, "🔋")
        .replace(/\{@battery\}/g, "🔋 85% (4.28 кВт·год)")
        .replace(/\{@load\}/g, "⚡ Заряджається: 1.5 А (80 Вт)")
        .replace(/\{@update_time\}/g, "🕒 Оновлено о 14:30")
        .replace(/\{time\?[^}]*\}/g, "🕒 Оновлено о 14:30")
        .replace(/\{bms_current\?[^}]*\}/g, "\n⚡ Заряджається: 1.5 А (80 Вт)")
        .replace(/\{battery_soc\}/g, "85")
        .replace(/\{ip\}/g, "192.168.1.50")
        .replace(/\{battery_voltage\}/g, "12.45")
        .replace(/\{mains1=on\?([^}]*)\}/g, "$1")
        .replace(/\{mains1=off\?[^}]*\}/g, "")
        .replace(/\\n/g, "\n");
      return json({ text: rendered });
    }
    if (url.pathname === "/api/automation") {
      const indexStr = url.searchParams.get("index");
      const form = new URLSearchParams(route.request().postData());
      const auto = {
        on: form.get("on"),
        sensor: form.get("sensor") || undefined,
        value: form.get("value") || undefined,
        step: form.get("step") ? Number(form.get("step")) : undefined,
        threshold: form.get("threshold") ? Number(form.get("threshold")) : undefined,
        hysteresis: form.get("hysteresis") ? Number(form.get("hysteresis")) : undefined,
        at: form.get("at") || undefined,
        every: form.get("every") ? Number(form.get("every")) : undefined,
        if: form.getAll("if"),
        do: form.get("do") || "send",
        text: form.get("text") || "",
      };
      if (indexStr !== null && indexStr !== "") {
        dev.texts.automations[parseInt(indexStr, 10)] = auto;
      } else {
        dev.texts.automations.push(auto);
      }
      dev.automationSaved = auto;
      return json("saved");
    }
    if (url.pathname === "/api/automation/delete") {
      const idx = parseInt(url.searchParams.get("index"), 10);
      dev.texts.automations.splice(idx, 1);
      dev.automationDeleted = idx;
      return json("deleted");
    }
    if (url.pathname === "/api/status") {
      const form = new URLSearchParams(route.request().postData());
      dev.texts.status = {
        every: Number(form.get("every")),
        important: (form.get("important") || "").split(",").filter(Boolean),
        bottom: form.get("bottom") === "1" || form.get("bottom") === "true",
      };
      dev.statusSaved = dev.texts.status;
      return json("saved");
    }
    if (url.pathname === "/api/clock") {
      if (route.request().method() === "POST") {
        const form = new URLSearchParams(route.request().postData());
        dev.clock.tz = form.get("tz") || route.request().postData();
        dev.clockSaved = dev.clock.tz;
        return json("saved");
      }
      return json(dev.clock);
    }
    if (url.pathname === "/api/test") {
      dev.testSent = true;
      return json("sent");
    }
    if (url.pathname === "/api/bot") {
      dev.saved = Object.fromEntries(new URLSearchParams(route.request().postData()));
      dev.stage = "dashboard";
      return json("saved");
    }
    return route.fulfill({ status: 404, body: "{}" });
  });
}

const BMS_READING = {
  age_s: 1, cells_mv: [3327, 3329, 3331, 3330],
  values: { battery_soc: "85", bms_voltage: "53.22", bms_energy: "4.28", bms_current: "-1.5", bms_power: "-80", bms_remaining: "42.8",
    bms_capacity: "50.0", bms_cycles: "3", bms_cell_min: "3.327", bms_cell_max: "3.331", bms_cell_delta: "0.004",
    bms_temp1: "20.7", bms_temp2: "20.7", bms_mosfet: "23.4", bms_charging: "так", bms_discharging: "ні" },
};

/* Battery screen: the BMS is asked only while its screen is open. */
/* Picks an option the way a user does: the DropdownMenu field, then the row. */
async function pick(page, select, value) {
  const index = await page.$eval(select, (node, v) => [...node.options].findIndex(o => o.value === v), value);
  await page.click(select + " + .op-dropdown-anchor .op-dropdown-trigger");
  await page.click(`.op-dropdown-menu .op-dropdown-item >> nth=${index}`);
  const now = await page.$eval(select, node => node.value);
  if (now !== value) throw new Error(`${select}: picked ${value}, has ${now}`);
}

async function runBms() {
  const browser = await chromium.launch({ executablePath: exe });
  const page = await browser.newPage({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 2 });
  const errors = [];
  page.on("pageerror", e => errors.push(e.message));
  const dev = device();
  dev.stage = "dashboard"; dev.setupAp = false; dev.link = { state: "connected", ssid: "Home", ip: "192.168.1.50" };
  dev.bms = { battery: null, bluetooth: true, link: "off", error: null, device: null, reading: null, scanning: false, found: [] };
  dev.bmsPolls = 0;
  // A divider set but nothing fitted: the pin is noise.
  dev.divider = { divider: { top_ohm: 330000, bottom_ohm: 10000 }, voltage_mv: null, noisy: true, spread_mv: 900 };
  await route(page, dev);
  // Plain http: the page copies through a hidden textarea; record what it copied.
  await page.addInitScript(() => {
    const copy = document.execCommand.bind(document);
    document.execCommand = (cmd, ...rest) => {
      if (cmd !== "copy") return copy(cmd, ...rest);
      window.copied = document.activeElement.value;
      return copy(cmd) || true;
    };
  });
  await page.goto("http://192.168.1.50/");
  await page.waitForFunction(() => document.querySelector("section.on").id === "s-dashboard");
  await page.waitForTimeout(3500);
  const pollsOnDashboard = dev.bmsPolls;
  await page.click("[data-go=bms]");
  await page.waitForSelector("#s-bms.on");
  await page.click("#bms-scan-btn");
  // The button spins for the whole search, not just for the request.
  await page.waitForTimeout(1000);
  const scanButton = await page.$eval("#bms-scan-btn", n => n.dataset.state);
  await page.waitForSelector("#bms-found .op-list-row button", { timeout: 6000 });
  await page.screenshot({ path: OUT + "/bms-0-found.png" });
  await page.click("#bms-found .op-list-row button");
  await page.waitForFunction(() => document.getElementById("bms-head").textContent.includes("85%"), null, { timeout: 6000 });
  const shown = await page.$eval("#bms-values", n => n.textContent);
  await page.click("#bms-values .op-list-row >> nth=0");
  const copied = await page.evaluate(() => window.copied);
  const copiedNote = await page.$eval("#bms-values .op-list-row", n => n.textContent);
  const noise = await page.evaluate(() => [document.getElementById("divider-value").textContent.includes("шум"),
    !document.getElementById("divider-noise").classList.contains("hidden")]);
  await page.screenshot({ path: OUT + "/bms-1-live.png", fullPage: true });
  await page.click("#back");
  await page.waitForSelector("#s-dashboard.on");
  const pollsLeaving = dev.bmsPolls;
  await page.waitForTimeout(4000);
  const pollsAfter = dev.bmsPolls;
  await browser.close();
  const ok = errors.length === 0 && pollsOnDashboard === 0 && pollsAfter === pollsLeaving && pollsLeaving > 0
    && dev.bmsSaved && dev.bmsSaved.address === "C8:47:8C:F2:7E:03" && dev.bmsSaved.random === ""
    && shown.includes("53.22 В")
    && copied === "{battery_soc}" && copiedNote.includes("скопійовано") && scanButton === "pending" && noise[0] && noise[1];
  if (!ok) process.exitCode = 1;
  console.log((ok ? "PASS " : "FAIL ") + "bms", JSON.stringify({ noise, scanButton, pollsOnDashboard, pollsLeaving, pollsAfter, saved: dev.bmsSaved, copied, copiedNote, errors }));
}

/* Messages system: status preview, template editing & preview, bad template error, automation save, and theme screenshots. */
async function runMessages() {
  const browser = await chromium.launch({ executablePath: exe });
  const page = await browser.newPage({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 2 });
  const errors = [];
  page.on("pageerror", e => errors.push(e.message));
  const dev = device();
  dev.stage = "dashboard"; dev.setupAp = false; dev.link = { state: "connected", ssid: "Home", ip: "192.168.1.50" };
  await route(page, dev);
  await page.goto("http://192.168.1.50/");
  await page.waitForSelector("#s-dashboard.on");

  // 1. Status preview renders and status config can be changed and tested
  await page.waitForFunction(() => document.getElementById("status-preview").textContent.length > 0, null, { timeout: 5000 });
  const statusPreview = await page.$eval("#status-preview", n => n.textContent);
  const statusEvery = await page.inputValue("#status-every");
  // The status template opens from the status section.
  await page.click("#status-edit");
  await page.waitForSelector("#s-text.on");
  const statusTemplate = await page.inputValue("#t-name");
  await page.click("#back");
  await page.waitForSelector("#s-dashboard.on");
  // TextField: SAVE only while the value differs, and no empty trailing gap.
  const saveHidden = !await page.isVisible("#device-save");
  await page.fill("#m-device_name", "Дім 2");
  const saveShown = await page.isVisible("#device-save");
  const saveFlush = await page.$eval("#device-field", f => Math.abs(f.getBoundingClientRect().right - f.querySelector(".op-field-save-slot").getBoundingClientRect().right) < 1);
  await page.fill("#m-device_name", "Дім");
  const saveGone = !await page.isVisible("#device-save");
  const fieldSave = {saveHidden, saveShown, saveFlush, saveGone};
  await page.fill("#status-every", "120");
  const box = () => page.$eval("#status-bottom", n => n.getAttribute("aria-checked") + "/" + n.querySelector(".op-checkbox-box").dataset.state);
  const bottomBefore = await box();
  await page.click("#status-bottom"); // toggles to false
  await page.waitForFunction(() => document.querySelector("#status-bottom .op-checkbox-box").dataset.state === "success", null, { timeout: 5000 });
  const bottomAfter = await box();
  await page.waitForFunction(() => document.querySelector("#status-bottom .op-checkbox-box").dataset.state === "idle", null, { timeout: 5000 });
  const checkbox = {bottomBefore, bottomAfter, bottomRest: await box()};
  await page.click("#status-save");
  await page.waitForFunction(() => document.getElementById("status-save").dataset.state === "success", null, { timeout: 3000 });

  // Test send button
  await page.click("#status-test");
  await page.waitForFunction(() => document.getElementById("status-test").dataset.state === "success", null, { timeout: 3000 });

  // 2. Templates list renders standard templates
  await page.waitForSelector("#templates-list .op-list-row");
  const templateRows = await page.$$eval("#templates-list .op-list-row", n => n.map(r => r.querySelector(".op-list-title").textContent));

  // 3. Open template editor for "svitlo"
  await page.click('#templates-list .op-list-row:has-text("svitlo")');
  await page.waitForSelector("#s-text.on");
  const nameReadonly = await page.$eval("#t-name", n => n.readOnly);

  // Highlight check with {@call} and {cond?…}
  await page.fill("#t-area", "{@load} {battery_voltage<12?низька} {battery_voltage}");
  await page.waitForTimeout(400);
  const litVars = await page.$$eval("#t-hl .v", n => n.map(s => s.textContent));
  const litCond = await page.$$eval("#t-hl .c", n => n.map(s => s.textContent));

  // 4. Bad template shows device's error in preview and highlight
  await page.fill("#t-area", "{nope}");
  await page.waitForFunction(() => document.getElementById("t-preview").classList.contains("bad") && document.getElementById("t-preview").textContent.includes("невідома"), null, { timeout: 4000 });
  const badPreviewText = await page.$eval("#t-preview", p => p.textContent);
  const flagged = await page.$$eval("#t-hl .x", n => n.map(s => s.textContent));

  // Saving bad template shows error
  await page.click("#t-save");
  await page.waitForFunction(() => document.getElementById("t-save").dataset.state === "error", null, { timeout: 3000 });
  const badSaveMsg = await page.$eval("#t-msg", m => m.textContent);

  // 5. Template edit saves
  const validEdit = "Мережа є! {@update_time}";
  await page.fill("#t-area", validEdit);
  await page.click("#t-save");
  await page.waitForFunction(() => document.getElementById("t-save").dataset.state === "success", null, { timeout: 3000 });

  // 6. Delete template that is in use shows device error
  await page.click("#t-delete");
  await page.waitForFunction(() => document.getElementById("t-delete").dataset.state === "error", null, { timeout: 3000 });
  const deleteInUseMsg = await page.$eval("#t-msg", m => m.textContent);

  // Back to dashboard
  await page.click("#back");
  await page.waitForSelector("#s-dashboard.on");

  // 7. Automations list renders and new automation saves
  const autoRows = await page.$$eval("#automations-list .op-list-row", n => n.map(r => r.querySelector(".op-list-title").textContent));
  // The important-sensor picker: current values in brackets after the
  // names, and the list scrolls under the finger instead of closing.
  await page.click("#imp-pick + .op-dropdown-anchor .op-dropdown-trigger");
  await page.waitForFunction(() => [...document.querySelectorAll(".op-dropdown-item")].some(i => i.textContent.endsWith(")")));
  const details = await page.$$eval(".op-dropdown-item", items => items.map(i => i.textContent));
  if (!details.includes("battery_soc (85 %)") || !details.includes("bms_energy (4.28 кВт·год)")) throw new Error("no current value in the picker: " + details);
  const scroller = ".op-dropdown-menu .op-scroll-contain";
  const listBox = await page.$eval(scroller, n => { const r = n.getBoundingClientRect(); return {x: r.x + r.width / 2, y: r.y + r.height / 2, scrollable: n.scrollHeight > n.clientHeight}; });
  await page.mouse.move(listBox.x, listBox.y);
  await page.mouse.wheel(0, 200);
  await page.waitForTimeout(300);
  const stillOpen = await page.$(scroller) !== null;
  const scrolled = await page.$eval(scroller, n => n.scrollTop).catch(() => -1);
  if (!stillOpen || (listBox.scrollable && scrolled <= 0)) throw new Error(`picker closed or did not scroll (open ${stillOpen}, top ${scrolled})`);
  await page.screenshot({ path: OUT + "/messages-4-picker.png" });
  await page.keyboard.press("Escape");
  await page.waitForSelector(".op-dropdown-menu", { state: "detached" });

  await page.click("#auto-add");
  await page.waitForSelector("#s-automation.on");
  await pick(page, "#a-on", "below");
  await pick(page, "#a-sensor", "battery_voltage");
  await page.fill("#a-thresh", "11.5");
  await page.fill("#a-hyst", "0.2");
  await page.click("#a-cond-add");
  await page.waitForSelector("#a-conditions input");
  await page.fill("#a-conditions input", "mains1=off");
  await pick(page, "#a-do", "send");
  await page.fill("#a-area", "Акумулятор розряджено: {battery_voltage} В");
  await page.click("#a-save");
  await page.waitForSelector("#s-dashboard.on");
  await page.waitForTimeout(500);
  const autoRowsAfter = await page.$$eval("#automations-list .op-list-row", n => n.map(r => r.querySelector(".op-list-title").textContent));

  // 8. Screenshots in both themes
  // Light theme
  await page.emulateMedia({ colorScheme: "light" });
  await page.$eval("#messages-card", n => n.scrollIntoView());
  await page.screenshot({ path: OUT + "/messages-0-light.png" });

  // Dark theme
  await page.emulateMedia({ colorScheme: "dark" });
  await page.waitForTimeout(600); // colour transitions settle before the shot
  await page.screenshot({ path: OUT + "/messages-1-dark.png" });

  // Open template in dark theme
  await page.click('#templates-list .op-list-row:has-text("svitlo")');
  await page.waitForSelector("#s-text.on");
  await page.screenshot({ path: OUT + "/messages-2-template-dark.png", fullPage: true });

  // Open automation in dark theme
  await page.click("#back");
  await page.waitForSelector("#s-dashboard.on");
  await page.click("#automations-list .op-list-row >> nth=0");
  await page.waitForSelector("#s-automation.on");
  await page.screenshot({ path: OUT + "/messages-3-automation-dark.png", fullPage: true });

  await browser.close();

  const ok = errors.length === 0
    && statusPreview.includes("Дім")
    && Object.values(fieldSave).every(Boolean) && statusTemplate === "status"
    && checkbox.bottomBefore === "true/selected" && checkbox.bottomAfter === "false/success" && checkbox.bottomRest === "false/idle"
    && statusEvery === "300"
    && dev.statusSaved && dev.statusSaved.every === 120 && dev.statusSaved.bottom === false
    && dev.testSent === true
    && templateRows.length === 7 && templateRows.includes("svitlo")
    && nameReadonly === true
    && litVars.includes("{@load}") && litCond.some(c => c.includes("battery_voltage<12?"))
    && badPreviewText.includes("невідома") && flagged.includes("{nope}")
    && badSaveMsg.includes("невідома")
    && dev.texts.templates.find(t => t.name === "svitlo")?.text === validEdit
    && deleteInUseMsg.includes("використовується")
    && autoRows.length === 1
    && dev.automationSaved && dev.automationSaved.on === "below" && dev.automationSaved.sensor === "battery_voltage"
      && dev.automationSaved.threshold === 11.5 && dev.automationSaved.hysteresis === 0.2
      && dev.automationSaved.if[0] === "mains1=off" && dev.automationSaved.text === "Акумулятор розряджено: {battery_voltage} В"
    && autoRowsAfter.length === 2;

  if (!ok) process.exitCode = 1;
  console.log((ok ? "PASS " : "FAIL ") + "messages", JSON.stringify({
    statusPreview, statusTemplate, fieldSave, checkbox, devStatus: dev.statusSaved, testSent: dev.testSent,
    templateRows: templateRows.length, nameReadonly, litVars, litCond,
    badPreviewText, flagged, badSaveMsg, deleteInUseMsg,
    autoRows: autoRows.length, autoRowsAfter: autoRowsAfter.length,
    automationSaved: dev.automationSaved, errors
  }));
}

/* Remote support: switch on with a server, connect now, see the session, end it. */
async function runRemote() {
  const browser = await chromium.launch({ executablePath: exe });
  const page = await browser.newPage({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 2 });
  const errors = [];
  page.on("pageerror", e => errors.push(e.message));
  const dev = device();
  dev.stage = "dashboard"; dev.setupAp = false; dev.link = { state: "connected", ssid: "Home", ip: "192.168.1.50" };
  await route(page, dev);
  await page.goto("http://192.168.1.50/");
  await page.waitForSelector("#s-dashboard.on");
  await page.click('[data-go="settings"]');
  await page.waitForSelector("#s-settings.on");
  const offTitle = await page.$eval("#remote-title", n => n.textContent);
  dev.slowState = 1500;
  await page.fill("#remote-server", "https://svitlo.example.com");
  await page.evaluate(() => {
    window.ariaLog = [];
    const node = document.getElementById("remote-switch");
    new MutationObserver(() => window.ariaLog.push(node.getAttribute("aria-checked"))).observe(node, { attributes: true, attributeFilter: ["aria-checked"] });
  });
  await page.click("#remote-switch");
  await page.waitForFunction(() => document.getElementById("remote-switch").getAttribute("aria-checked") === "true", null, { timeout: 6000 });
  await page.waitForFunction(() => document.getElementById("remote-sub").textContent.includes("59 хв"), null, { timeout: 6000 });
  await page.waitForTimeout(3500);
  // A state poll that left before the save must not flip the switch back.
  const flips = await page.evaluate(() => window.ariaLog.slice(window.ariaLog.indexOf("true")).filter(v => v !== "true").length);
  await page.$eval("#remote-card", n => n.scrollIntoView());
  await page.screenshot({ path: OUT + "/remote-0-on.png" });
  await page.click("#remote-connect");
  await page.waitForFunction(() => document.getElementById("remote-title").textContent.includes("ПІДКЛЮЧЕНО"), null, { timeout: 6000 });
  const dashboardRow = await page.$eval("#d-remote", n => n.textContent);
  await page.$eval("#remote-card", n => n.scrollIntoView());
  await page.screenshot({ path: OUT + "/remote-1-session.png" });
  await page.click("#remote-end");
  await page.waitForFunction(() => !document.getElementById("remote-title").textContent.includes("ПІДКЛЮЧЕНО"), null, { timeout: 6000 });
  await browser.close();
  const ok = errors.length === 0 && offTitle.includes("ВИМКНЕНО") && dev.remoteSaved
    && dev.remoteSaved.enabled === "1" && dev.remoteSaved.server === "https://svitlo.example.com"
    && dashboardRow.includes("підключено") && dev.remoteEnded && flips === 0;
  if (!ok) process.exitCode = 1;
  console.log((ok ? "PASS " : "FAIL ") + "remote", JSON.stringify({ offTitle, flips, saved: dev.remoteSaved, dashboardRow, ended: dev.remoteEnded, errors }));
}

/* The second input: off and unseen by default; switched on it takes a
   name (the placeholder if none is typed) and shows on the dashboard. */
/* Input 2: one input says "light", two say which is which; the switch in
   the settings follows it and turns it off through a restart. */
/* Without a BMS: the pack type and cells give the charge from the voltage, with its table. */
async function runPack() {
  const browser = await chromium.launch({ executablePath: exe });
  const page = await browser.newPage({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 2 });
  const errors = [];
  page.on("pageerror", e => errors.push(e.message));
  const dev = device();
  dev.stage = "dashboard"; dev.setupAp = false; dev.link = { state: "connected", ssid: "Home", ip: "192.168.1.50" };
  dev.bms = { battery: null, bluetooth: true, link: "off", error: null, device: null, reading: null, scanning: false, found: [] };
  dev.divider = { divider: { top_ohm: 268600, bottom_ohm: 10000 }, voltage_mv: 52160, noisy: false, spread_mv: 4, pack: null, soc: null, table: null };
  await route(page, dev);
  await page.goto("http://192.168.1.50/");
  await page.waitForSelector("#s-dashboard.on");
  await page.click("[data-go=bms]");
  await page.waitForSelector("#s-bms.on");
  await page.waitForFunction(() => document.getElementById("divider-value").textContent.includes("52.16"));
  const before = await page.evaluate(() => [document.getElementById("divider-value").textContent.includes("Заряд"),
    document.getElementById("pack-table").classList.contains("hidden")]);
  await pick(page, "#d-chem", "lifepo4");
  await page.fill("#d-cells", "16");
  await page.click("#divider-btn");
  await page.waitForFunction(() => document.getElementById("divider-value").textContent.includes("50 %"), null, { timeout: 6000 });
  await page.click("#pack-table summary");
  const rows = await page.$$eval("#pack-rows .op-list-row", rs => rs.map(r => r.textContent));
  const shown = await page.$eval("#divider-value", n => n.textContent);
  await page.screenshot({ path: OUT + "/pack.png", fullPage: true });
  await browser.close();
  const saved = dev.dividerSaved || {};
  const ok = errors.length === 0 && !before[0] && before[1]
    && saved.chemistry === "lifepo4" && saved.cells === "16" && saved.top === "268600"
    && shown.includes("{battery_soc}") && rows.length === 11 && rows[0].includes("100 %") && rows[0].includes("54.40 В");
  if (!ok) process.exitCode = 1;
  console.log((ok ? "PASS " : "FAIL ") + "pack", JSON.stringify({ before, saved, shown, first: rows[0], count: rows.length, errors }));
}

async function runMains2() {
  const browser = await chromium.launch({ executablePath: exe });
  const page = await browser.newPage({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 2 });
  const errors = [];
  page.on("pageerror", e => errors.push(e.message));
  const dev = device();
  dev.stage = "dashboard"; dev.setupAp = false; dev.link = { state: "connected", ssid: "Home", ip: "192.168.1.50" };
  await route(page, dev);
  await page.goto("http://192.168.1.50/");
  await page.waitForSelector("#s-dashboard.on");
  await page.waitForFunction(() => document.getElementById("power-text").textContent === "СВІТЛО Є", null, { timeout: 6000 });
  const one = await page.$eval("#power-text", n => n.textContent);
  const hiddenWithOne = await page.$eval("#mains2-row", n => n.classList.contains("hidden"));
  const offWithOne = await page.$eval("#mains2-switch", n => n.getAttribute("aria-checked")) === "false";
  dev.mains2 = { power: { present: false, lasted: "2 хв" } };
  await page.waitForFunction(() => document.getElementById("mains2-text").textContent.includes("МЕРЕЖА 2"), null, { timeout: 6000 });
  const rows = [await page.$eval("#power-text", n => n.textContent), await page.$eval("#mains2-text", n => n.textContent)];
  const badge = await page.$eval("#mains2-badge", n => n.className);
  await page.screenshot({ path: OUT + "/mains2-dashboard.png" });
  const onWithTwo = await page.$eval("#mains2-switch", n => n.getAttribute("aria-checked")) === "true";
  // No mains 1, yet the pin of input 2 has voltage: shown, for checking the wiring.
  dev.mains2 = { power: { present: false, lasted: "2 хв" }, input: true };
  await page.waitForFunction(() => document.getElementById("mains2-text").textContent.includes("ВХОДІ"), null, { timeout: 6000 });
  const wired = [await page.$eval("#mains2-text", n => n.textContent), await page.$eval("#mains2-for", n => n.textContent), await page.$eval("#mains2-badge", n => n.className)];
  await page.screenshot({ path: OUT + "/mains2-input-only.png" });
  await page.evaluate(() => show("settings"));
  await page.click("#mains2-switch");
  await page.waitForFunction(() => document.getElementById("mains2-msg").textContent === "Мережу 2 вимкнено.", null, { timeout: 15000 });
  await page.screenshot({ path: OUT + "/mains2-switch.png" });
  const posted = dev.mains2Posted;
  const offAfter = await page.$eval("#mains2-switch", n => n.getAttribute("aria-checked")) === "false";
  const hiddenAfter = await page.$eval("#mains2-row", n => n.classList.contains("hidden"));
  await browser.close();
  const ok = errors.length === 0 && one === "СВІТЛО Є" && hiddenWithOne && offWithOne
    && rows[0] === "МЕРЕЖА 1: НАПРУГА Є" && rows[1] === "МЕРЕЖА 2: НАПРУГИ НЕМАЄ" && badge.includes("alarm")
    && onWithTwo && posted === "on=" && offAfter && hiddenAfter
    && wired[0] === "МЕРЕЖА 2: НА ВХОДІ НАПРУГА Є" && wired[1] === "без мережі 1 не враховується" && wired[2].includes("online");
  if (!ok) process.exitCode = 1;
  console.log((ok ? "PASS " : "FAIL ") + "mains2", JSON.stringify({ one, hiddenWithOne, offWithOne, rows, badge, wired, onWithTwo, posted, offAfter, hiddenAfter, errors }));
}

/* The saved Wi-Fi: shown on the Wi-Fi screen only through remote support. */
async function runSavedWifi() {
  const browser = await chromium.launch({ executablePath: exe });
  const errors = [];
  const seen = {};
  for (const relayed of [false, true]) {
    const page = await browser.newPage({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 2 });
    page.on("pageerror", e => errors.push(e.message));
    const dev = device();
    dev.stage = "dashboard"; dev.setupAp = false; dev.link = { state: "connected", ssid: "Home", ip: "192.168.1.50" };
    dev.relayed = relayed;
    await route(page, dev);
    await page.goto("http://192.168.1.50/");
    await page.waitForSelector("#s-dashboard.on");
    await page.click('#s-dashboard [data-go="wifi"]');
    await page.waitForSelector("#s-wifi.on");
    if (relayed) {
      await page.waitForFunction(() => !document.getElementById("saved-wifi-card").classList.contains("hidden"), null, { timeout: 6000 });
      await page.screenshot({ path: OUT + "/saved-wifi.png" });
    } else {
      await page.waitForTimeout(1500);
    }
    seen[relayed ? "relayed" : "local"] = await page.$eval("#saved-wifi-card", n => n.classList.contains("hidden") ? null : n.innerText.replace(/\s+/g, " ").trim());
    await page.close();
  }
  await browser.close();
  const ok = errors.length === 0 && seen.local === null
    && seen.relayed && seen.relayed.includes("Home") && seen.relayed.includes("secret 123");
  if (!ok) process.exitCode = 1;
  console.log((ok ? "PASS " : "FAIL ") + "saved-wifi", JSON.stringify({ seen, errors }));
}

/* Home Assistant: defaults shown, the switch saves, the password goes out only when typed. */
/* An own bot over the build's: the dashboard offers the build's back, once. */
async function runBuiltInBot() {
  const browser = await chromium.launch({ executablePath: exe });
  const page = await browser.newPage({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 2 });
  const errors = [];
  page.on("pageerror", e => errors.push(e.message));
  const dev = device();
  dev.stage = "dashboard"; dev.setupAp = false; dev.link = { state: "connected", ssid: "Home", ip: "192.168.1.50" };
  dev.chatId = 222851064; dev.botBuiltIn = -5341119753;
  await route(page, dev);
  await page.goto("http://192.168.1.50/");
  await page.waitForSelector("#s-dashboard.on");
  // Not on the dashboard: it belongs with the bot.
  await page.waitForFunction(() => document.getElementById("d-chat").textContent === "222851064", null, { timeout: 6000 });
  const onDashboard = await page.$$eval("#s-dashboard button", ns => ns.some(n => /збірки/.test(n.textContent) && n.offsetParent));
  await page.click('#s-dashboard [data-go="bot"]');
  await page.waitForSelector("#s-bot.on");
  await page.waitForFunction(() => !document.getElementById("bot-built-in-card").classList.contains("hidden"), null, { timeout: 6000 });
  const text = await page.$eval("#bot-built-in-card", n => n.innerText.replace(/\s+/g, " ").trim());
  await page.screenshot({ path: OUT + "/bot-built-in.png" });
  await page.click("#bot-built-in-btn");
  await page.waitForSelector("#s-dashboard.on", { timeout: 6000 });
  await page.waitForFunction(() => document.getElementById("test-msg").textContent.startsWith("Повернуто бота зі збірки"), null, { timeout: 6000 });
  await page.waitForFunction(() => document.getElementById("d-chat").textContent === "-5341119753", null, { timeout: 6000 });
  const chat = await page.$eval("#d-chat", n => n.textContent);
  await browser.close();
  const label = text;
  const ok = errors.length === 0 && !onDashboard && text.includes("-5341119753") && text.includes("власний бот") && dev.forgot && chat === "-5341119753";
  if (!ok) process.exitCode = 1;
  console.log((ok ? "PASS " : "FAIL ") + "built-in-bot", JSON.stringify({ onDashboard, label, forgot: dev.forgot, chat, errors }));
}

// A build with MQTT only: no bot, texts, remote support or BMS on the page,
// and nothing asked of them.
async function runFeatures() {
  const browser = await chromium.launch({ executablePath: exe });
  const page = await browser.newPage({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 2 });
  const errors = [];
  page.on("pageerror", e => errors.push(e.message));
  const dev = device();
  dev.stage = "dashboard"; dev.setupAp = false; dev.link = { state: "connected", ssid: "Home", ip: "192.168.1.50" };
  dev.features = ["mqtt"]; dev.remote = null;
  await route(page, dev);
  await page.goto("http://192.168.1.50/");
  await page.waitForSelector("#s-dashboard.on");
  const shown = id => page.$eval(id, n => n.offsetParent !== null);
  const dashboard = {
    telegram: await shown("#d-telegram"), remote: await shown("#d-remote"), mqtt: await shown("#d-mqtt"),
    test: await shown("#test-btn"), bot: await shown('[data-go="bot"]'), templates: await shown("#templates-list"),
    status: await shown("#status-preview"), device: await shown("#m-device_name"),
  };
  await page.screenshot({ path: OUT + "/features-0-dashboard.png", fullPage: true });
  await page.click('[data-go="settings"]');
  await page.waitForSelector("#s-settings.on");
  await page.waitForFunction(() => document.getElementById("mqtt-host").value === "homeassistant.local", null, { timeout: 6000 });
  const settings = { mqtt: await shown("#mqtt-card"), remote: await shown("#remote-card") };
  await page.click("#back");
  await page.waitForSelector("#s-dashboard.on");
  await page.click('[data-go="bms"]');
  await page.waitForSelector("#s-bms.on");
  await page.waitForTimeout(500);
  const bms = { scan: await shown("#bms-scan-btn"), divider: await shown("#divider-form") };
  await page.screenshot({ path: OUT + "/features-1-battery.png", fullPage: true });
  await browser.close();
  const asked = [...new Set(dev.asked)].filter(p => /^\/api\/(texts|bms|wifi\/saved|values|remote|inverter)/.test(p));
  const ok = errors.length === 0 && asked.length === 0
    && !dashboard.telegram && !dashboard.remote && dashboard.mqtt && !dashboard.test && !dashboard.bot
    && !dashboard.templates && !dashboard.status && dashboard.device
    && settings.mqtt && !settings.remote && !bms.scan && bms.divider;
  if (!ok) process.exitCode = 1;
  console.log((ok ? "PASS " : "FAIL ") + "features", JSON.stringify({ dashboard, settings, bms, asked, errors }));
}

// The search says which BMS each device is and which build reads it: a
// probe build offers none to choose, a JK build only what it reads.
async function runProbe() {
  const browser = await chromium.launch({ executablePath: exe });
  const errors = [];
  const found = [
    { name: "ANT-BLE16ZMUB", address: "16:AA:22:02:23:45", random: false, rssi: -79, likely: true, kind: "ant", confirmed: true, title: "ANT BMS", feature: "bms-ant" },
    { name: "JK-B2A24S", address: "C8:47:8C:F2:7E:03", random: false, rssi: -60, likely: true, kind: "jk", confirmed: true, title: "JK BMS", feature: "bms-jk" },
    { name: "Battery", address: "28:D4:1E:37:E8:CE", random: false, rssi: -89, likely: true, kind: null, confirmed: false, title: null, feature: null },
    { serial: "F074504823026120237", address: null, rssi: -21 },
  ];
  const look = async (features, shot) => {
    const page = await browser.newPage({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 2 });
    page.on("pageerror", e => errors.push(e.message));
    const dev = device();
    dev.stage = "dashboard"; dev.setupAp = false; dev.link = { state: "connected", ssid: "Home", ip: "192.168.1.50" };
    dev.features = features;
    dev.bms = { probe: features.includes("bms-probe") || undefined, battery: null, bluetooth: true, link: "off", error: null, device: null, reading: null, scanning: false, found: [] };
    dev.scanFound = found;
    await route(page, dev);
    await page.goto("http://192.168.1.50/");
    await page.waitForSelector("#s-dashboard.on");
    await page.click('[data-go="bms"]');
    await page.waitForSelector("#s-bms.on");
    await page.click("#bms-scan-btn");
    await page.waitForFunction(() => document.querySelectorAll("#bms-found .op-list-item").length === 4, null, { timeout: 8000 });
    const rows = await page.$$eval("#bms-found .op-list-item", items => items.map(i => [i.textContent.includes("Обрати"), i.querySelector(".op-list-subtitle")?.textContent || ""]));
    const intro = await page.$eval("#s-bms", s => s.innerText.includes("лише визначає, яка BMS поруч"));
    await page.screenshot({ path: OUT + "/" + shot, fullPage: true });
    await page.close();
    return { rows, intro };
  };
  const probe = await look(["bms-probe"], "probe-0-found.png");
  const jk = await look(["bms-jk"], "probe-1-jk-build.png");
  await browser.close();
  const ok = errors.length === 0 && probe.intro && !jk.intro
    && probe.rows.every(([choose]) => !choose)
    && probe.rows[0][1].includes("це ANT BMS · фіча «bms-ant»")
    && probe.rows[1][1].includes("це JK BMS · фіча «bms-jk»")
    && probe.rows[2][1].includes("схоже на BMS")
    && probe.rows[3][1] === "F074504823026120237 · точка доступу, -21 дБм · фіча «bms-felicity»" && !jk.rows[3][0]
    && !jk.rows[0][0] && jk.rows[1][0] && jk.rows[2][0]
    && jk.rows[1][1].endsWith("це JK BMS");
  if (!ok) process.exitCode = 1;
  console.log((ok ? "PASS " : "FAIL ") + "probe", JSON.stringify({ probe, jk, errors }));
}

/* A Felicity build: one battery on the home network, one only on the air
   (its own access point), which is given the home network. */
// The inverter's card on the dashboard: each flow which way it goes, the
// grid's phases, and why the line is down when it is.
async function runInverter() {
  const browser = await chromium.launch({ executablePath: exe });
  const page = await browser.newPage({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 2 });
  const errors = [];
  page.on("pageerror", e => errors.push(e.message));
  const dev = device();
  dev.stage = "dashboard"; dev.setupAp = false; dev.link = { state: "connected", ssid: "Home", ip: "192.168.1.50" };
  dev.features = ["telegram", "inverter-deye-3p"]; dev.remote = null;
  dev.inverter = { model: "Deye (3 фази)", link: "connected", error: null, reading: { age_s: 4, values: {
    solar_w: 4200, grid_w: -913, load_w: 1420, battery_w: -1850, battery_soc: 87, battery_mv: 53160, battery_ma: -34800,
    grid_phase_dv: [2301, 2288, 2315], grid_phase_w: [-310, -305, -298], temperature_dc: 423, counters: {} } } };
  await route(page, dev);
  await page.goto("http://192.168.1.50/");
  await page.waitForSelector("#s-dashboard.on");
  await page.waitForFunction(() => document.querySelectorAll("#inv-values .op-list-item").length > 0, null, { timeout: 6000 });
  const rows = await page.$$eval("#inv-values .op-list-item", ns => ns.map(n => n.innerText.trim().replace(/\s+/g, " ")));
  const head = await page.$eval("#inv-head", n => n.textContent);
  await page.screenshot({ path: OUT + "/inverter-0-dashboard.png", fullPage: true });
  dev.inverter = { model: "Deye (3 фази)", link: "failed", error: "інвертор не відповідає (перевірте дроти й адресу)", reading: null };
  await page.waitForFunction(() => document.getElementById("inv-sub").textContent.startsWith("помилка"), null, { timeout: 6000 });
  const failed = { sub: await page.$eval("#inv-sub", n => n.textContent), rows: await page.$$eval("#inv-values .op-list-item", ns => ns.length) };
  await page.screenshot({ path: OUT + "/inverter-1-failed.png", fullPage: true });
  dev.inverter = { model: "Пошук інвертора", link: "connected", error: null, searched: true, reading: null,
    found: "Deye (3 фази), SN AH12345678 · фіча «inverter-deye-3p»" };
  await page.waitForFunction(() => document.getElementById("inv-sub").textContent.startsWith("знайдено"), null, { timeout: 6000 });
  const probe = { head: await page.$eval("#inv-head", n => n.textContent), sub: await page.$eval("#inv-sub", n => n.textContent) };
  await page.screenshot({ path: OUT + "/inverter-2-probe.png", fullPage: true });
  await browser.close();
  const ok = errors.length === 0 && head === "DEYE (3 ФАЗИ)"
    && JSON.stringify(rows) === JSON.stringify(["Сонце 4.2 кВт", "Мережа продаю 913 Вт", "Напруга мережі 230 В / 229 В / 232 В",
      "Будинок 1.4 кВт", "Заряд акумулятора 87 %", "Акумулятор заряд 1.9 кВт", "Температура 42.3 °C"])
    && failed.sub === "помилка: інвертор не відповідає (перевірте дроти й адресу)" && failed.rows === 0
    && probe.head === "ПОШУК ІНВЕРТОРА" && probe.sub === "знайдено: Deye (3 фази), SN AH12345678 · фіча «inverter-deye-3p»";
  if (!ok) process.exitCode = 1;
  console.log((ok ? "PASS " : "FAIL ") + "inverter", JSON.stringify({ head, rows, failed, probe, errors }));
}

async function runFelicity() {
  const browser = await chromium.launch({ executablePath: exe });
  const errors = [];
  const page = await browser.newPage({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 2 });
  page.on("pageerror", e => errors.push(e.message));
  const dev = device();
  dev.stage = "dashboard"; dev.setupAp = false; dev.link = { state: "connected", ssid: "Home", ip: "192.168.1.50" };
  dev.features = ["bms-felicity"];
  dev.bms = { felicity: true, battery: null, link: "off", error: null, device: null, reading: null, scanning: false, found: [], joining: null, joined: null };
  dev.scanFound = [
    { serial: "F074504823026120237", address: null, rssi: -21 },
    { serial: "F075704831426060274", address: "192.168.1.20", rssi: null },
  ];
  await route(page, dev);
  await page.goto("http://192.168.1.50/");
  await page.waitForSelector("#s-dashboard.on");
  await page.click('[data-go="bms"]');
  await page.waitForSelector("#s-bms.on");
  const intro = await page.$eval("#s-bms", s => s.innerText.includes("Батарея Felicity читається по Wi-Fi"));
  await page.click("#bms-scan-btn");
  await page.waitForFunction(() => document.querySelectorAll("#bms-found .op-list-item").length === 2, null, { timeout: 8000 });
  const rows = await page.$$eval("#bms-found .op-list-item", items => items.map(i => i.innerText.replace(/\s+/g, " ")));
  await page.screenshot({ path: OUT + "/felicity-0-found.png", fullPage: true });
  await page.click("#bms-found .op-list-item:nth-child(1) button");
  await page.waitForFunction(() => document.getElementById("bms-msg").textContent.includes("Передаю батареї"), null, { timeout: 4000 });
  const away = await page.$eval("#bms-msg", n => n.textContent);
  await page.screenshot({ path: OUT + "/felicity-1-joining.png", fullPage: true });
  await page.waitForFunction(() => document.getElementById("bms-msg").textContent.includes("отримала домашню мережу"), null, { timeout: 8000 });
  await page.click("#bms-found .op-list-item:nth-child(2) button");
  await page.waitForFunction(() => !document.getElementById("bms-live").classList.contains("hidden"), null, { timeout: 6000 });
  const chosen = await page.$eval("#bms-chosen", n => n.textContent);
  await page.screenshot({ path: OUT + "/felicity-2-chosen.png", fullPage: true });
  await browser.close();
  const ok = errors.length === 0 && intro
    && rows[0].includes("Felicity F074504823026120237") && rows[0].includes("точка доступу, -21 дБм") && rows[0].includes("Додати в мережу")
    && rows[1].includes("у мережі, 192.168.1.20") && rows[1].includes("Обрати")
    && dev.joinAsked === "F074504823026120237" && away.includes("зникне зі зв'язку")
    && dev.bmsSaved.serial === "F075704831426060274" && dev.bmsSaved.address === "192.168.1.20"
    && chosen.includes("F075704831426060274");
  if (!ok) process.exitCode = 1;
  console.log((ok ? "PASS " : "FAIL ") + "felicity", JSON.stringify({ rows, away, chosen, saved: dev.bmsSaved, errors }));
}

async function runWiredBms() {
  const browser = await chromium.launch({ executablePath: exe });
  const errors = [];
  const page = await browser.newPage({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 2 });
  page.on("pageerror", e => errors.push(e.message));
  const dev = device();
  dev.stage = "dashboard"; dev.setupAp = false; dev.link = { state: "connected", ssid: "Home", ip: "192.168.1.50" };
  dev.features = ["bms-jk-rs485"];
  dev.bms = { wired: true, battery: { name: "JK-PB", address: "RS485, адреса 1" }, link: "connected", error: null,
    device: { model: "JK_PB2A16S20P", hardware: "15A", software: "15.38" },
    reading: BMS_READING, scanning: false, found: [] };
  await route(page, dev);
  await page.goto("http://192.168.1.50/");
  await page.waitForSelector("#s-dashboard.on");
  await page.click('[data-go="bms"]');
  await page.waitForSelector("#s-bms.on");
  await page.waitForFunction(() => !document.getElementById("bms-live").classList.contains("hidden"), null, { timeout: 6000 });
  const chosen = await page.$eval("#bms-chosen", n => n.textContent);
  const scan = await page.$eval("#bms-scan-btn", b => b.offsetParent !== null);
  const intro = await page.$eval("#s-bms", s => s.innerText.includes("під'єднана дротом"));
  const model = await page.$eval("#bms-device", n => n.textContent);
  await page.screenshot({ path: OUT + "/bms-wired.png", fullPage: true });
  await browser.close();
  const ok = errors.length === 0 && intro && !scan && chosen === "JK-PB по дроту, RS485, адреса 1."
    && model.startsWith("JK_PB2A16S20P");
  if (!ok) process.exitCode = 1;
  console.log((ok ? "PASS " : "FAIL ") + "wired bms", JSON.stringify({ chosen, scan, intro, model, errors }));
}

async function runWiredAuto() {
  const browser = await chromium.launch({ executablePath: exe });
  const errors = [];
  const page = await browser.newPage({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 2 });
  page.on("pageerror", e => errors.push(e.message));
  const dev = device();
  dev.stage = "dashboard"; dev.setupAp = false; dev.link = { state: "connected", ssid: "Home", ip: "192.168.1.50" };
  dev.features = ["bms-wired-auto"];
  dev.bms = { wired: true, searching: true, battery: null, link: "failed", error: "BMS не відповідає (перевірте дроти й адресу)",
    device: null, reading: null, scanning: false, found: [] };
  await route(page, dev);
  await page.goto("http://192.168.1.50/");
  await page.waitForSelector("#s-dashboard.on");
  await page.click('[data-go="bms"]');
  await page.waitForSelector("#s-bms.on");
  await page.waitForFunction(() => document.getElementById("bms-chosen").textContent.length > 0, null, { timeout: 6000 });
  const chosen = await page.$eval("#bms-chosen", n => n.textContent);
  const live = await page.$eval("#bms-live", n => n.offsetParent !== null);
  const intro = await page.$eval("#s-bms", s => s.innerText.includes("сама визначає, яка BMS на дроті"));
  await page.screenshot({ path: OUT + "/bms-wired-auto.png", fullPage: true });
  await browser.close();
  const ok = errors.length === 0 && intro && !live && chosen.startsWith("Шукаю BMS на лінії");
  if (!ok) process.exitCode = 1;
  console.log((ok ? "PASS " : "FAIL ") + "wired auto", JSON.stringify({ chosen, live, intro, errors }));
}

async function runMqtt() {
  const browser = await chromium.launch({ executablePath: exe });
  const page = await browser.newPage({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 2 });
  const errors = [];
  page.on("pageerror", e => errors.push(e.message));
  const dev = device();
  dev.stage = "dashboard"; dev.setupAp = false; dev.link = { state: "connected", ssid: "Home", ip: "192.168.1.50" };
  await route(page, dev);
  await page.goto("http://192.168.1.50/");
  await page.waitForSelector("#s-dashboard.on");
  const shownOff = await page.$eval("#d-mqtt", n => n.textContent);
  await page.click('[data-go="settings"]');
  await page.waitForSelector("#s-settings.on");
  await page.waitForFunction(() => document.getElementById("mqtt-host").value === "homeassistant.local", null, { timeout: 6000 });
  const port = await page.$eval("#mqtt-port", n => n.value);
  const defaults = await page.$eval("#mqtt-user", n => n.value) + "/" + await page.$eval("#mqtt-password", n => n.placeholder);
  await page.fill("#mqtt-user", "monitor");
  await page.fill("#mqtt-password", "secret");
  await page.click("#mqtt-switch");
  await page.waitForFunction(() => document.getElementById("mqtt-switch").getAttribute("aria-checked") === "true", null, { timeout: 6000 });
  const placeholder = await page.$eval("#mqtt-password", n => n.placeholder);
  await page.$eval("#mqtt-card", n => n.scrollIntoView());
  await page.screenshot({ path: OUT + "/mqtt-0-settings.png" });
  await page.click("#mqtt-save");
  await page.waitForFunction(() => document.getElementById("mqtt-msg").textContent.includes("Збережено"), null, { timeout: 6000 });
  const state = await page.$eval("#mqtt-state", n => n.textContent);
  await browser.close();
  const [first, second] = dev.mqttSaved;
  const ok = errors.length === 0 && shownOff === "вимкнено" && port === "1883" && defaults === "mqttuser/збережено, не змінюється"
    && first && first.enabled === "1" && first.user === "monitor" && first.password === "secret"
    && second && !("password" in second) && second.enabled === "1"
    && placeholder === "збережено, не змінюється" && state === "Зараз: підключено до homeassistant.local.";
  if (!ok) process.exitCode = 1;
  console.log((ok ? "PASS " : "FAIL ") + "mqtt", JSON.stringify({ shownOff, port, defaults, saved: dev.mqttSaved, placeholder, state, errors }));
}

/* Resources: polled only while open; the fullest stack first. */
async function runSystem() {
  const browser = await chromium.launch({ executablePath: exe });
  const page = await browser.newPage({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 2 });
  const errors = [];
  page.on("pageerror", e => errors.push(e.message));
  const dev = device();
  dev.stage = "dashboard"; dev.setupAp = false; dev.link = { state: "connected", ssid: "Home", ip: "192.168.1.50" };
  await route(page, dev);
  await page.goto("http://192.168.1.50/");
  await page.waitForSelector("#s-dashboard.on");
  await page.waitForTimeout(2500);
  const pollsClosed = dev.systemPolls || 0;
  await page.click('[data-go="system"]');
  await page.waitForSelector("#s-system.on");
  await page.waitForFunction(() => document.querySelectorAll("#sys-cpu .op-progress").length === 2, null, { timeout: 6000 });
  const cores = await page.$$eval("#sys-cpu .op-progress-value", n => n.map(v => v.textContent));
  const tasks = await page.$$eval("#sys-tasks .op-list-title", n => n.map(v => v.textContent));
  const ram = await page.$eval("#sys-memory .op-progress-value", n => n.textContent);
  const about = await page.$eval("#sys-device", n => n.textContent);
  await page.screenshot({ path: OUT + "/system-0.png", fullPage: true });
  await page.click("#back");
  await page.waitForSelector("#s-dashboard.on");
  const pollsLeaving = dev.systemPolls;
  await page.waitForTimeout(2500);
  const pollsAfter = dev.systemPolls;
  await browser.close();
  const ok = errors.length === 0 && pollsClosed === 0 && pollsAfter === pollsLeaving
    && cores.join() === "13 %,3.3 %" && tasks.join() === "ipc0,IDLE0,notifier,wifi"
    && ram === "223 КБ / 283 КБ" && about.includes("1 д 2 год 3 хв") && about.includes("-61 дБм")
    && about.includes("мережа 1 GPIO13, мережа 2 GPIO35, акумулятор GPIO36") && about.includes("мережа 1: 100 з 100, мережа 2: 0 з 100");
  if (!ok) process.exitCode = 1;
  console.log((ok ? "PASS " : "FAIL ") + "system", JSON.stringify({ pollsClosed, pollsLeaving, pollsAfter, cores, tasks, ram, about, errors }));
}

/* The admin opens the panel on the shared screen as soon as it loads,
   before the device's state is in: the way back must still be there. */
async function runOpenedOnScreen() {
  const browser = await chromium.launch({ executablePath: exe });
  const page = await browser.newPage({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 2 });
  const errors = [];
  page.on("pageerror", e => errors.push(e.message));
  const dev = device();
  dev.stage = "dashboard"; dev.setupAp = false; dev.link = { state: "connected", ssid: "Home", ip: "192.168.1.50" };
  await route(page, dev);
  let release;
  const held = new Promise(resolve => { release = resolve; });
  let first = true;
  await page.route("**/api/state", async r => {
    if (first) { first = false; await held; }
    await r.fallback();
  });
  await page.goto("http://192.168.1.50/", { waitUntil: "domcontentloaded" });
  await page.evaluate(() => show("settings"));
  release();
  await page.waitForFunction(() => state && state.stage === "dashboard", null, { timeout: 5000 });
  await page.waitForTimeout(500);
  const view = await page.$eval("section.on", s => s.id);
  const back = await page.$eval("#back", b => !b.classList.contains("hidden"));
  await page.screenshot({ path: OUT + "/opened-on-screen.png" });
  if (back) {
    await page.click("#back");
    await page.waitForSelector("#s-dashboard.on", { timeout: 3000 });
  }
  await browser.close();
  const ok = errors.length === 0 && view === "s-settings" && back;
  if (!ok) process.exitCode = 1;
  console.log((ok ? "PASS " : "FAIL ") + "opened-on-screen", JSON.stringify({ view, back, errors }));
}

/* Bot step: choosing a forum topic saves it as the destination. */
async function runBot() {
  const browser = await chromium.launch({ executablePath: exe });
  const page = await browser.newPage({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 2 });
  const errors = [];
  page.on("pageerror", e => errors.push(e.message));
  const dev = device();
  dev.stage = "bot"; dev.setupAp = false;
  dev.link = { state: "connected", ssid: "Home", ip: "192.168.1.50" };
  await route(page, dev);
  await page.goto("http://192.168.1.50/");
  await page.fill("#token", "123456789:AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsaw");
  await page.click("#token-btn");
  await page.waitForSelector("#chats .op-list-row");
  const kinds = await page.$$eval("#chats .op-list-row .op-list-subtitle", nodes => nodes.map(n => n.textContent));
  await page.screenshot({ path: OUT + "/topic-0-chats.png" });
  await page.click("#chats .op-list-row >> nth=0 >> button");
  await page.waitForFunction(() => document.querySelector("section.on").id === "s-dashboard", null, { timeout: 5000 });
  await browser.close();
  const ok = errors.length === 0 && dev.saved && dev.saved.chat_id === "-500" && dev.saved.thread_id === "7"
    && kinds[0].startsWith("гілка форуму");
  if (!ok) process.exitCode = 1;
  console.log((ok ? "PASS " : "FAIL ") + "topic", JSON.stringify({ saved: dev.saved, kinds, errors }));
}

async function run(scenario) {
  const browser = await chromium.launch({ executablePath: exe });
  const page = await browser.newPage({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 2 });
  const errors = [];
  page.on("pageerror", e => errors.push(e.message));
  const dev = device();
  await route(page, dev);
  // Through the captive portal the page lives on the setup address.
  await page.goto(scenario.portal ? "http://192.168.71.1/" : "http://192.168.1.50/");
  await page.waitForSelector("#networks .op-list-row");
  await page.click("#networks .op-list-row >> nth=0");
  await page.fill("#join-pass", scenario.password);
  await page.screenshot({ path: OUT + "/" + scenario.name + "-0-picked.png" });
  await page.click("#join-btn");
  const states = [];
  const sample = async label => states.push(label + ": " + await page.$eval("#join-btn", b => b.dataset.state + (b.querySelector(".op-btn-content .op-c-success, .op-btn-content .op-c-error") ? "+icon" : "")));
  await page.waitForTimeout(300); await sample("0.3s");
  await page.screenshot({ path: OUT + "/" + scenario.name + "-1-pending.png", clip: { x: 16, y: 280, width: 360, height: 140 } });
  await page.waitForTimeout(2000); await sample("2.3s");
  // The device answers at 3 s; the page polls every second.
  await page.waitForFunction(() => ["success", "error"].includes(document.getElementById("join-btn").dataset.state), null, { timeout: 5000 });
  await sample("result");
  await page.screenshot({ path: OUT + "/" + scenario.name + "-2-result.png" });
  // The result holds 800 ms (flash 500 + tail 300); the screenshot above takes some of it.
  await page.waitForTimeout(400); states.push("+0.4s: " + await page.$eval("#join-btn", b => b.dataset.state)); // icon or label: either is right here
  await page.waitForTimeout(1400); await sample("+1.8s");
  const view = await page.$eval("section.on", s => s.id);
  const font = await page.evaluate(() => document.fonts.check('14px "Operator Mono"') && [...document.fonts].some(f => f.family.includes("Operator Mono") && f.status === "loaded"));
  const msg = await page.$eval("#join-msg", m => m.textContent);
  await page.screenshot({ path: OUT + "/" + scenario.name + "-3-after.png" });
  if (scenario.portal && view === "s-move") {
    await page.click("#close-btn");
    await page.waitForFunction(() => document.getElementById("close-btn").dataset.state === "success", null, { timeout: 3000 });
    await page.screenshot({ path: OUT + "/" + scenario.name + "-4-closing.png" });
  }
  await browser.close();
  const expected = scenario.expect;
  const ok = errors.length === 0 && font && view === expected.view && states.join() === expected.states.join()
    && dev.closed === Boolean(expected.closed);
  if (!ok) process.exitCode = 1;
  console.log((ok ? "PASS " : "FAIL ") + scenario.name, JSON.stringify({ states, view, font, closed: dev.closed, msg, errors }));
}

// The button waits for the device's verdict, not for the request: it stays
// pending while connecting, then flashes the icon, the label, and fades out.
const timeline = result => ["0.3s: pending", "2.3s: pending", "result: " + result + "+icon", "+0.4s: " + result, "+1.8s: idle"];

// readme-shots.js takes the mock device from here.
module.exports = { device, route, exe, BMS_READING };

if (require.main === module) (async () => {
  await run({ name: "wrong", portal: true, password: "wrong", expect: { view: "s-wifi", states: timeline("error") } });
  // In the portal, success leads to the screen that sends the user home,
  // whose button closes the setup network.
  await run({ name: "portal", portal: true, password: "right", expect: { view: "s-move", states: timeline("success"), closed: true } });
  // From the home network (changing Wi-Fi later) it goes straight on.
  await run({ name: "home", password: "right", expect: { view: "s-bot", states: timeline("success") } });
  await runBot();
  await runBms();
  await runPack();
  await runMessages();
  await runRemote();
  await runMains2();
  await runBuiltInBot();
  await runSavedWifi();
  await runMqtt();
  await runFeatures();
  await runProbe();
  await runFelicity();
  await runWiredBms();
  await runWiredAuto();
  await runInverter();
  await runSystem();
  await runOpenedOnScreen();
})().catch(e => { console.error(e); process.exit(1); });
