# Send HexNotch feedback to Gmail

The Send feedback form sends the feedback type, message, optional reply email, and app version to a Cloudflare Worker. The Worker uses Resend to send the report to one configured Gmail inbox. The desktop build contains the public endpoint URL. The Resend key and destination live in the Worker.

## Set up Resend and Cloudflare

1. Sign up for [Resend](https://resend.com/signup). Its [free Email API plan](https://resend.com/features/email-api) includes up to 100 emails per day and 3,000 per month.
2. [Verify a domain or subdomain](https://resend.com/docs/dashboard/domains/introduction) you control by adding the DNS records Resend provides. A sending address such as `HexNotch <feedback@mail.example.com>` can use the verified domain while reports go to your Gmail.
3. Create a [sending-only API key](https://resend.com/docs/dashboard/api-keys/introduction) for that domain.
4. From this directory, sign in and deploy the Worker with Wrangler. Enter each value when prompted. [Cloudflare Worker secrets](https://developers.cloudflare.com/workers/configuration/secrets/)

```powershell
npx wrangler@4 login
npx wrangler@4 deploy
npx wrangler@4 secret put RESEND_API_KEY
npx wrangler@4 secret put FEEDBACK_FROM
npx wrangler@4 secret put FEEDBACK_TO
```

Use the Resend key for `RESEND_API_KEY`, your verified sender for `FEEDBACK_FROM`, and your Gmail address for `FEEDBACK_TO`.

HexNotch builds use the production feedback Worker by default. To build against a different Worker, set the GitHub Actions **repository variable** `HEXNOTCH_FEEDBACK_URL` to that Worker URL including `/feedback`, or set the same environment variable before building from the repository root.

```powershell
$env:HEXNOTCH_FEEDBACK_URL = 'https://hexnotch-feedback.<your-subdomain>.workers.dev/feedback'
cargo build --locked
```

Open the new build, go to **Settings → Send feedback**, and send a short test report to confirm it reaches Gmail.

The Worker limits submissions per IP and per Cloudflare location, and Resend applies the account’s sending quota. Resend can deduplicate retries that reuse the same submission key. [Cloudflare rate limits](https://developers.cloudflare.com/workers/runtime-apis/bindings/rate-limit/) · [Resend idempotency keys](https://resend.com/docs/dashboard/emails/idempotency-keys)

Run the Worker tests with `node --test feedback-worker/index.test.mjs` from the repository root. They use a mocked email provider.

## Optional automatic error reports

**Settings → General → Privacy & diagnostics → Send error reports** is off by default, including for existing installations. Enabling it records static error categories and Rust panic locations. Dynamic error values and panic payloads are deliberately omitted; reports identify the failing operation and source site rather than capturing full exception text. Native access violations, forced termination, and errors that are silently ignored by the app are not captured.

The desktop posts to `/telemetry` on this same Worker. Deploy the updated Worker (`npx wrangler@4 deploy` from `feedback-worker`) before distributing the new desktop build. It uses the existing secrets and inbox; no API key is embedded in the desktop. To override the endpoint at build time, set `HEXNOTCH_TELEMETRY_URL` to an HTTPS URL including `/telemetry`.

Reports contain only the app version, UTC Unix timestamp, static error category, repository-relative source location (or dependency source filename), and a random per-report ID. There is no installation or device ID. Cloudflare receives the sender’s IP address; Resend receives the report and the Worker’s network metadata. The Worker does not include that IP in the report email or log request bodies.

Local history and pending reports are stored in `%LOCALAPPDATA%\wi-notch\diagnostics\errors.json`, capped at 32 entries each. A source site is recorded at most once per process session, with at most 32 sites per session. The sender makes at most one attempt per minute, retries failures with the same report ID, and sleeps when there is no work. Queued reports survive restart while consent remains enabled. Resend deduplication is limited to the provider’s idempotency retention window.

Disabling stops further attempts and clears both local history and pending reports. An already active request may complete. Reports already delivered remain in the configured inbox until the owner deletes them; there is no automatic deletion of those emails. Settings shows a warning if saving consent or deleting local logs fails. No real reports are sent by the unit tests; Worker delivery tests mock the email provider.
