const MAX_BODY_BYTES = 24 * 1024;
const TYPES = {
  question: "Question",
  bug_report: "Bug report",
  feature_request: "Feature request",
};

function reply(status) {
  return new Response(null, {
    status,
    headers: {
      "Cache-Control": "no-store",
      ...(status === 429 ? { "Retry-After": "60" } : {}),
      ...(status === 405 ? { Allow: "POST" } : {}),
    },
  });
}

async function readReport(request) {
  // Enforce the limit even on requests without Content-Length.
  const buffer = new Uint8Array(MAX_BODY_BYTES);
  const reader = request.body?.getReader();
  if (!reader) return { status: 422 };
  let length = 0;
  while (true) {
    const { done, value } = await reader.read();
    if (done) break;
    if (length + value.byteLength > buffer.byteLength) {
      await reader.cancel();
      return { status: 413 };
    }
    buffer.set(value, length);
    length += value.byteLength;
  }

  const data = JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(buffer.subarray(0, length)));
  if (!data || typeof data !== "object" || typeof data.kind !== "string" || !Object.hasOwn(TYPES, data.kind)
      || typeof data.message !== "string" || typeof data.version !== "string") {
    return { status: 422 };
  }
  const message = data.message.trim();
  if (!message || [...message].length > 4_000 || !/^[0-9A-Za-z.+-]{1,64}$/.test(data.version)) {
    return { status: 422 };
  }
  const email = data.reply_email ?? "";
  if (typeof email !== "string" || email.length > 254
      || (email && !/^[^@\s\u0000-\u001f\u007f]+@[^@\s\u0000-\u001f\u007f]+\.[^@\s\u0000-\u001f\u007f]+$/u.test(email))) {
    return { status: 422 };
  }
  return { message, email, version: data.version, kind: TYPES[data.kind] };
}

export default {
  async fetch(request, env) {
    if (new URL(request.url).pathname !== "/feedback") return reply(404);
    if (request.method !== "POST") return reply(405);
    if (request.headers.get("Content-Type")?.split(";")[0].trim().toLowerCase() !== "application/json") {
      return reply(415);
    }
    if (Number(request.headers.get("Content-Length")) > MAX_BODY_BYTES) return reply(413);
    const id = request.headers.get("Idempotency-Key") ?? "";
    if (!/^[a-f0-9]{32}$/.test(id)) return reply(422);
    if (!env.RESEND_API_KEY || !env.FEEDBACK_TO || !env.FEEDBACK_FROM) return reply(503);

    const ip = request.headers.get("CF-Connecting-IP") ?? "unknown";
    if (!(await env.REPORTS_PER_IP.limit({ key: ip })).success) return reply(429);

    let report;
    try {
      report = await readReport(request);
    } catch {
      return reply(422);
    }
    if (report.status) return reply(report.status);
    if (!(await env.REPORTS_PER_LOCATION.limit({ key: "feedback" })).success) return reply(429);

    try {
      const sent = await fetch("https://api.resend.com/emails", {
        method: "POST",
        redirect: "error",
        signal: AbortSignal.timeout(12_000),
        headers: {
          Authorization: "Bearer " + env.RESEND_API_KEY,
          "Content-Type": "application/json",
          "Idempotency-Key": "hexnotch-feedback/" + id,
        },
        body: JSON.stringify({
          from: env.FEEDBACK_FROM,
          to: [env.FEEDBACK_TO],
          subject: "[HexNotch] " + report.kind,
          text: "HexNotch " + report.version + "\n\n" + report.message,
          ...(report.email ? { reply_to: report.email } : {}),
        }),
      });
      if (sent.ok) return reply(202);
      const error = await sent.json().catch(() => null);
      const code = typeof error?.name === "string" && /^[a-z_]{1,48}$/.test(error.name)
        ? error.name
        : "unknown";
      console.warn("Feedback email rejected by Resend", sent.status, code);
      return reply(sent.status === 429 ? 429 : 502);
    } catch (error) {
      console.warn("Feedback email request failed", error instanceof Error ? error.name : "unknown");
      return reply(502);
    }
  },
};
