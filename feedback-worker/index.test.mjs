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
