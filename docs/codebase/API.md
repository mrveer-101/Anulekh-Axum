# Anulekh backend (Rust / Axum) — reference

The backend serves the mobile/web app, the admin panel and integrations. Every source file starts with a
`//!` module comment; this page is the overview.

## Modules (`src/`)

| Module | Responsibility |
|---|---|
| `main.rs` | Builds `AppState` (database, OTP store, admin sessions), runs migrations, registers all routes, serves `/uploads/*` and the logo. |
| `db.rs` | Connects to Turso (`libsql://…`) or a local SQLite file (`DATABASE_URL`), runs `schema.sql` plus additive column migrations, keeps remote connections warm. |
| `query.rs` | `POST /api/query` — the generic, Supabase-style data endpoint the app uses for almost all reads/writes. |
| `auth.rs` | Sign-up/sign-in (email, phone or username), OTP flows (currently paused), forgot/reset password, Google sign-in, account deletion. |
| `admin.rs`, `admin_auth.rs`, `admin.html` | Admin panel UI and API (users, verification, requests, applications, tickets, stats); cookie session login using `ADMIN_USERNAME`/`ADMIN_PASSWORD`. |
| `storage.rs` | Media uploads: Cloudflare R2 presigned URLs, or base64 upload to local `uploads/` when R2 isn't configured. |
| `matching.rs` | `POST /api/recommendations` — ranks scribes for a request (language, location, availability, ratings). |
| `sos.rs` | City SOS reserve pool and SOS claim. |
| `achievements.rs` | Scribe badges and HTML certificates. |
| `ai.rs` | `POST /api/ai/parse-hall-ticket` — Gemini parses an uploaded hall ticket to pre-fill the request form. |
| `whatsapp.rs` | WhatsApp notifications (Twilio / UltraMsg). |
| `version.rs` | `GET /api/system/version` — latest/minimum app version, force-update flag, "what's new" text (all from env vars). |
| `bin/seed_test_accounts.rs` | Development helper that creates test accounts (⚠️ also writes to the Turso database in `.env`). |

## `POST /api/query`

```json
{
  "table": "exam_requests",
  "action": "select",                         // select | insert | update | delete
  "filters": [{ "column": "student_id", "value": "ab12cd34", "operator": "eq" }],   // eq (default) | neq
  "data": { "status": "matched" },            // insert / update only
  "sortField": "created_at", "sortAscending": false,
  "limit": 20, "single": false
}
```

Response: `{ "data": [rows] }`, or `{ "data": row | null }` when `single` is true.

* Filters are joined with `AND` and bound as parameters. Only `eq` and `neq` exist — **`gte`/`lte` sent by
  the app's query builder are treated as `=`** (no `<`, `>`, `IN`, `LIKE`, `IS NULL`).
* ⚠️ The endpoint has **no authentication or table allow-list**, and filter column names / `data` keys are
  interpolated into the SQL unchecked. Any client can read or modify any table. See known issues.

## Endpoints

| Method & path | Handler | Purpose |
|---|---|---|
| `GET /` | `admin::index` | Admin panel (`admin.html`) |
| `POST /api/admin/login`, `/logout`, `GET /api/admin/check-auth` | `admin_auth` | Admin session |
| `GET /api/admin/users`, `/requests`, `/applications`, `/tickets`, `/stats`, `/sos-pool` | `admin`, `sos` | Admin data |
| `POST /api/admin/verify-scribe`, `/delete-user`, `/delete-request`, `/modify-request`, `/resolve-ticket`, `/delete-ticket`, `/delete-application` | `admin` | Admin actions |
| `POST /api/auth/signup`, `/signin`, `/send-otp`, `/verify-otp-signup`, `/forgot-password`, `/reset-password`, `/google-login`, `/delete-account` | `auth` | Accounts |
| `POST /api/query` | `query` | Generic data access (above) |
| `POST /api/recommendations` | `matching` | Scribe recommendations |
| `POST /api/sos/claim` | `sos` | Claim an SOS request |
| `GET /api/scribe/achievements/:scribe_id`, `GET /api/certificates/view/:scribe_id` | `achievements` | Badges, certificate page |
| `POST /api/support/create` | `admin` | Create support ticket |
| `POST /api/ai/parse-hall-ticket` | `ai` | Hall-ticket parsing |
| `POST /api/notifications/whatsapp` | `whatsapp` | Send WhatsApp message |
| `POST /api/storage/presigned-url`, `/api/storage/upload`, `GET /uploads/*path` | `storage`, `main` | Media |
| `GET /api/system/version` | `version` | App update info |
| `GET /logo.png`, `/api/logo.png` | `main` | Brand logo |

## Configuration (environment)

`DATABASE_URL`, `TURSO_AUTH_TOKEN`, `PORT`, `ADMIN_USERNAME`, `ADMIN_PASSWORD`, `SMTP_PASSWORD`,
`TWILIO_*`, `ULTRAMSG_*`, `GEMINI_API_KEY`, `R2_ACCOUNT_ID`, `R2_ACCESS_KEY_ID`, `R2_SECRET_ACCESS_KEY`,
`R2_BUCKET_NAME`, `R2_PUBLIC_DOMAIN`, `LATEST_VERSION`, `LATEST_VERSION_CODE`, `MIN_SUPPORTED_VERSION(_CODE)`,
`FORCE_UPDATE`, `PLAY_STORE_URL`, `MARKET_URL`. Use `DATABASE_URL=local.db` for development.

Data model: see `Anulekh-Native/docs/codebase/05-data-model.md` and `schema.sql`.
