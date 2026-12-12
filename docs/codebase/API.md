# Anulekh backend (Rust / Axum) — reference

The backend serves the mobile/web app, the admin panel and integrations. Every source file starts with a
`//!` module comment; this page is the overview.

## Modules (`src/`)

| Module | Responsibility |
|---|---|
| `main.rs` | Builds `AppState` (database, OTP store, admin sessions, pending local uploads, upload rate limit), runs migrations, sets CORS (`CORS_ORIGINS`), registers all routes, serves public `/uploads/*` (local dev) and the logo. |
| `db.rs` | Connects to Turso (`libsql://…`) or a local SQLite file (`DATABASE_URL`), runs `schema.sql` plus additive column migrations, keeps remote connections warm. |
| `query.rs` | `POST /api/query` — the generic, query-builder style data endpoint the app uses for almost all reads/writes. |
| `auth.rs` | Sign-up/sign-in (email, phone or username), OTP flows (currently paused), forgot/reset password, Google sign-in, account deletion. |
| `admin.rs`, `admin_auth.rs`, `admin.html` | Admin panel UI and API (users, verification, requests, applications, tickets, stats); cookie session login using `ADMIN_USERNAME`/`ADMIN_PASSWORD`. |
| `storage.rs` | Direct media uploads: checks each request against `RULES` (kind → allowed types, max size, public/private bucket), signs a 15-min R2 PUT link with type + size, admin-only view links for private files; local-disk stand-in when R2 isn't configured. |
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
| `POST /api/storage/presigned-url` | `storage` | Upload link: body `{kind, content_type, size_bytes, user_id}` → `{upload_url, file_key, public_url \| null, storage_type, content_type, private}` |
| `PUT /api/storage/upload-direct?key=` | `storage` | Local development only (404 when R2 is set): accepts one issued key, exact type + size |
| `GET /api/admin/private-file?key=` | `storage` | Admin session required → 5-min signed R2 link (or local file) for `proof` / `ticket` files |
| `POST /api/storage/upload` | `storage` | Legacy base64 upload — disabled unless `ALLOW_BASE64_UPLOAD=1` |
| `GET /uploads/*path` | `main` | Public local files (development) |
| `GET /api/system/version` | `version` | App update info |
| `GET /logo.png`, `/api/logo.png` | `main` | Brand logo |

## Configuration (environment)

`DATABASE_URL`, `TURSO_AUTH_TOKEN`, `PORT`, `ADMIN_USERNAME`, `ADMIN_PASSWORD`, `SMTP_PASSWORD`,
`TWILIO_*`, `ULTRAMSG_*`, `GEMINI_API_KEY`, `GOOGLE_CLIENT_IDS` (accepted Google Sign-In client IDs), `R2_ACCOUNT_ID`, `R2_ACCESS_KEY_ID`, `R2_SECRET_ACCESS_KEY`,
`R2_BUCKET_NAME`, `R2_PRIVATE_BUCKET_NAME`, `R2_PUBLIC_DOMAIN`, `CORS_ORIGINS`, `ALLOW_BASE64_UPLOAD`, `LATEST_VERSION`, `LATEST_VERSION_CODE`, `MIN_SUPPORTED_VERSION(_CODE)`,
`FORCE_UPDATE`, `PLAY_STORE_URL`, `MARKET_URL`. Use `DATABASE_URL=local.db` for development.

Data model: see `Anulekh-Native/docs/codebase/DATA.md` and `schema.sql`.
