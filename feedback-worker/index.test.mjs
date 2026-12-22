import assert from "node:assert/strict";
import test from "node:test";
import worker from "./index.mjs";

const id = "0123456789abcdef0123456789abcdef";
const report = {
  kind: "bug_report",
  message: "Overlay disappears when switching monitors.",
  reply_email: "reporter@example.test",
  version: "1.6.0",
};

const allowed = { limit: async () => ({ success: true }) };
const env = {
  RESEND_API_KEY: "test-token",
  FEEDBACK_FROM: "HexNotch <feedback@example.test>",
  FEEDBACK_TO: "owner@example.test",
  REPORTS_PER_IP: allowed,
  REPORTS_PER_LOCATION: allowed,
};

function request(body = JSON.stringify(report)) {
  return new Request("https://worker.example.test/feedback", {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      "Idempotency-Key": id,
    },
    body,
  });
}

test("forwards validated feedback to the configured inbox", async (t) => {
  const mail = t.mock.method(globalThis, "fetch", async () => new Response(null, { status: 200 }));
  const result = await worker.fetch(request(JSON.stringify({
    ...report,
    to: "untrusted@example.test",
    from: "untrusted@example.test",
  })), env);
  assert.equal(result.status, 202);
  const [url, options] = mail.mock.calls[0].arguments;
  assert.equal(url, "https://api.resend.com/emails");
  assert.equal(options.headers["Idempotency-Key"], "hexnotch-feedback/" + id);
  assert.deepEqual(JSON.parse(options.body), {
    from: env.FEEDBACK_FROM,
    to: [env.FEEDBACK_TO],
    subject: "[HexNotch] Bug report",
    text: "HexNotch 1.6.0\n\n" + report.message,
    reply_to: report.reply_email,
  });
});

test("rejects invalid, oversized and rate-limited submissions without sending", async (t) => {
  const mail = t.mock.method(globalThis, "fetch", async () => {
    throw new Error("The email provider must not be called.");
  });
  assert.equal((await worker.fetch(request("{"), env)).status, 422);
  assert.equal((await worker.fetch(request(JSON.stringify({ ...report, message: " " })), env)).status, 422);
  assert.equal((await worker.fetch(request(JSON.stringify({ ...report, reply_email: "a@example.test\nextra" })), env)).status, 422);
  assert.equal((await worker.fetch(request("x".repeat(25 * 1024)), env)).status, 413);
  const blocked = { limit: async () => ({ success: false }) };
  const limited = await worker.fetch(request(), { ...env, REPORTS_PER_IP: blocked });
  assert.equal(limited.status, 429);
  assert.equal(limited.headers.get("Retry-After"), "60");
  assert.equal((await worker.fetch(request(), { ...env, REPORTS_PER_LOCATION: blocked })).status, 429);
  assert.equal(mail.mock.callCount(), 0);
});

test("returns an error when the email provider declines a report", async (t) => {
  t.mock.method(globalThis, "fetch", async () => new Response("provider error", { status: 401 }));
  const result = await worker.fetch(request(), env);
  assert.equal(result.status, 502);
  assert.equal(await result.text(), "");
});

const diagnostic = {
  id,
  version: "1.7.0",
  occurred_at: 1797897600,
  category: "Could not initialize the tray icon",
  source: "src/ui/notch.rs:788",
};
function telemetryRequest(data = diagnostic) {
  const original = request(JSON.stringify(data));
  return new Request("https://worker.example.test/telemetry", original);
}

test("delivers structured diagnostics without adding personal data to email", async (t) => {
  const mail = t.mock.method(globalThis, "fetch", async () => new Response(null, { status: 200 }));
  assert.equal((await worker.fetch(telemetryRequest(), env)).status, 202);
  const [, options] = mail.mock.calls[0].arguments;
  const email = JSON.parse(options.body);
  assert.equal(options.headers["Idempotency-Key"], "hexnotch-telemetry/" + id);
  assert.equal(email.subject, "[HexNotch] Automatic error report");
  assert.match(email.text, /Could not initialize the tray icon/);
  assert.match(email.text, /src\/ui\/notch.rs:788/);
  assert.equal(email.reply_to, undefined);
  assert.deepEqual(email.to, [env.FEEDBACK_TO]);
});

test("rejects telemetry with extra data, invalid sources and invalid timestamps", async (t) => {
  const mail = t.mock.method(globalThis, "fetch", async () => {
    throw new Error("Invalid reports must not be forwarded");
  });
  for (const invalid of [
    { ...diagnostic, message: "private content" },
    { ...diagnostic, reply_email: "private@example.test" },
    { ...diagnostic, source: "C:/Users/Person/Project/src/main.rs:1" },
    { ...diagnostic, source: "../private.rs:1" },
    { ...diagnostic, source: "/home/person/private.rs:1" },
    { ...diagnostic, occurred_at: -1 },
    { ...diagnostic, occurred_at: Number.MAX_SAFE_INTEGER },
    { ...diagnostic, category: "Error\nInjected header" },
    { ...diagnostic, id: "0".repeat(32) },
  ]) assert.equal((await worker.fetch(telemetryRequest(invalid), env)).status, 422);
  assert.equal(mail.mock.callCount(), 0);
});

test("rate limits telemetry and preserves its retry key on provider failure", async (t) => {
  const mail = t.mock.method(globalThis, "fetch", async () => new Response(null, { status: 503 }));
  const blocked = { limit: async () => ({ success: false }) };
  assert.equal((await worker.fetch(telemetryRequest(), { ...env, REPORTS_PER_IP: blocked })).status, 429);
  assert.equal(mail.mock.callCount(), 0);
  assert.equal((await worker.fetch(telemetryRequest(), env)).status, 502);
  assert.equal((await worker.fetch(telemetryRequest(), env)).status, 502);
  assert.equal(mail.mock.calls[0].arguments[1].headers["Idempotency-Key"],
    mail.mock.calls[1].arguments[1].headers["Idempotency-Key"]);
});
