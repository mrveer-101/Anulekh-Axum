# Anulekh Backend (Axum) — Architecture Guide

A beginner-friendly map of the **Rust / Axum** backend: every module, every API route, the
database, and how the mobile app talks to it. Read this once and the whole server will make sense.

> **What is this?** The backend server for Anulekh — the platform that connects
> visually-impaired / disabled **students** with volunteer **scribes**. This server handles
> login, stores all data, sends OTP emails/SMS, scans hall tickets with AI, and serves a
> browser-based **admin dashboard**. The mobile app (`Native-Mobile`) is the only "customer"
> that calls it (plus an admin using a web browser).

---

## 1. The 10,000-foot view

```
 Mobile app (Native-Mobile)              Admin in a web browser
        │                                        │
        │  HTTP JSON (fetch)                     │  opens  http://server/
        ▼                                        ▼
 ┌──────────────────────────────────────────────────────────┐
 │                Axum web server  (main.rs)                  │
 │   routes requests to the right handler function:          │
 │   auth · query · admin · ai                               │
 └──────────────────────────────────────────────────────────┘
        │                          │                 │
        ▼                          ▼                 ▼
  SQLite / Turso DB        Gmail SMTP + Twilio    Google Gemini
  (via libsql)             (OTP email & SMS)      (hall-ticket OCR)
```

**Tech stack**
| Piece | What it is |
| --- | --- |
| **Rust** | The language. Fast, memory-safe, compiled to a single binary. |
| **Axum** | The web framework — maps URLs to Rust functions ("handlers"). |
| **Tokio** | The async runtime that lets the server handle many requests at once. |
| **libsql** | The database driver. Talks to a local **SQLite** file *or* a remote **Turso** cloud DB with the same code. |
| **lettre** | Sends OTP emails over Gmail SMTP. |
| **reqwest** | Makes outgoing HTTP calls (to Twilio for SMS, and to Google Gemini). |

---

## 2. Folder / file structure

```
Anulekh - Axum/
├── Cargo.toml          ← project manifest: dependencies & crate name ("anulekh-axum")
├── Cargo.lock          ← exact locked dependency versions
├── schema.sql          ← the database tables (baked into the binary at build time)
├── local.db            ← the local SQLite database file (used when DATABASE_URL=local.db)
├── Dockerfile          ← how to build & run in a container (used for cloud deploy)
├── .env / .env.example ← configuration & secrets (see §7)
│
└── src/
    ├── main.rs   ← ENTRY POINT: starts the server, defines the route table
    ├── db.rs     ← opens the DB connection & runs schema migrations on startup
    ├── auth.rs   ← signup, signin, OTP, password reset, Google login
    ├── query.rs  ← the generic "database gateway" the mobile app uses for everything
    ├── admin.rs  ← admin dashboard: list users/requests, verify scribes, tickets, …
    ├── ai.rs     ← Gemini-powered hall-ticket (admit card) scanning
    └── admin.html← the entire admin dashboard UI (one self-contained web page)
```

That's the whole backend — **7 source files.** Small and readable.

---

## 3. `main.rs` — the entry point & route table

This is where you start reading. It does three things:

1. **Boots the server:** loads `.env`, connects to the database (`db.rs`), runs migrations.
2. **Holds shared state** in an `AppState` struct that every handler receives:
   ```rust
   pub struct AppState {
       pub db: libsql::Connection,                          // the DB connection
       pub otps: Mutex<HashMap<String, (String,String,Instant)>>, // in-memory OTP codes
   }
   ```
   (OTP codes live in memory, not the DB — they expire after 5 minutes.)
3. **Defines the route table** — the master list of "URL → handler function":

| Method & Path | Handler | Purpose |
| --- | --- | --- |
| `GET  /` | `admin::index` | Serves the admin dashboard web page |
| `POST /api/auth/signup` | `auth::signup` | Create a student account |
| `POST /api/auth/signin` | `auth::signin` | Log in with email/phone + password |
| `POST /api/auth/send-otp` | `auth::send_otp` | Email + SMS a 6-digit code (scribe signup) |
| `POST /api/auth/verify-otp-signup` | `auth::verify_otp_signup` | Check the codes & create the account |
| `POST /api/auth/delete-account` | `auth::delete_account` | Erase a user and all their data |
| `POST /api/auth/forgot-password` | `auth::forgot_password` | Email a reset code |
| `POST /api/auth/reset-password` | `auth::reset_password` | Set a new password using the code |
| `POST /api/auth/google-login` | `auth::google_login` | Log in / auto-register with a Google token |
| `POST /api/query` | `query::database_query` | **The generic data gateway** (see §5) |
| `GET  /api/admin/users` | `admin::get_users` | List all users + profiles |
| `GET  /api/admin/requests` | `admin::get_requests` | List all exam + assignment requests |
| `POST /api/admin/verify-scribe` | `admin::verify_scribe` | Approve a scribe's verification |
| `POST /api/admin/delete-user` | `admin::delete_user` | Remove a user |
| `POST /api/admin/delete-request` | `admin::delete_request` | Remove a request |
| `POST /api/admin/modify-request` | `admin::modify_request` | Edit an exam request |
| `GET  /api/admin/tickets` | `admin::get_tickets` | List support tickets |
| `POST /api/admin/resolve-ticket` | `admin::resolve_ticket` | Mark a ticket resolved |
| `POST /api/admin/delete-ticket` | `admin::delete_ticket` | Remove a ticket |
| `GET  /api/admin/applications` | `admin::get_applications` | List scribe applications |
| `POST /api/admin/delete-application` | `admin::delete_application` | Remove an application |
| `POST /api/support/create` | `admin::create_ticket` | User raises a support ticket |
| `POST /api/ai/parse-hall-ticket` | `ai::parse_hall_ticket` | Scan an admit card with Gemini |

The server then listens on `0.0.0.0:$PORT` (default **3000**), with permissive CORS so both
the phone APK and a web browser can connect.

---

## 4. `db.rs` — database connection & migrations

- **`get_connection()`** reads `DATABASE_URL`. If it starts with `libsql://`/`http(s)://` it
  connects to a **remote Turso** database; otherwise it opens a **local SQLite file**
  (e.g. `local.db`). Same code path either way — that's the beauty of libsql.
- **`run_migrations()`** runs `schema.sql` (which is compiled *into* the binary via
  `include_str!`) using `CREATE TABLE IF NOT EXISTS`, so starting the server always ensures
  the tables exist. It then runs a few `ALTER TABLE … ADD COLUMN` statements for columns added
  later, ignoring the "already exists" error so upgrades are safe to re-run.

### The database tables (`schema.sql`)
| Table | Holds |
| --- | --- |
| `users` | id, email, **password** (⚠ stored as plain text — see §8) |
| `profiles` | everything else about a user: name, phone, role, languages, Aadhaar, education, disability info, availability slots… |
| `exam_requests` | a student's request for a scribe for an exam |
| `assignment_requests` | a student's request for help writing an assignment |
| `scribe_applications` | a scribe applying to (or being invited to) a request |
| `notifications` | in-app notifications per user |
| `chat_messages` | 1-to-1 messages between a matched student & scribe |
| `support_tickets` | help requests raised by users |
| `scribe_reviews` | student's detailed rating of a scribe after an exam |
| `student_reviews` | scribe's rating of a student |

---

## 5. `query.rs` — the generic data gateway ⭐

This is the most important module to understand, because **the mobile app does almost all of
its reading and writing through this one endpoint.**

On the app side, code like `supabase.from('exam_requests').select('*').eq('status','pending')`
becomes a single `POST /api/query` with a JSON body describing the operation:

```json
{
  "table": "exam_requests",
  "action": "select",
  "filters": [{ "column": "status", "value": "pending", "operator": "eq" }],
  "sortField": "created_at",
  "sortAscending": false
}
```

`database_query()` then:
1. **Checks the table is allowed** — only the names in `ALLOWED_TABLES` are permitted.
2. **Dispatches** on `action` → `handle_select`, `handle_insert`, `handle_update`, or
   `handle_delete`.
3. Each handler **builds a SQL statement** and runs it, returning `{ "data": … }`.

So instead of writing a dedicated endpoint for every screen, the app has one flexible gateway.
(This mirrors how the Supabase client used to work — which is why the app's client file is
still called `supabase.ts`.)

> ⚠️ **Security note:** table **names** are checked against an allow-list, but **column names**
> (in filters, sorting, inserts, updates) are put straight into the SQL string. See §8.

---

## 6. The other modules

### `auth.rs` — accounts & login
- **Students** sign up with just email + password (`signup`).
- **Scribes** verify via **two OTPs**: an email code (Gmail SMTP via `lettre`) *and* an SMS
  code (Twilio via `reqwest`), checked in `verify_otp_signup`.
- **Forgot/reset password** emails a single code and updates the password.
- **Google login** verifies the Google ID token (or accepts a `"mock-google-token"` for
  testing) and auto-creates the account if new.
- Helper functions `send_smtp_email()` and `send_twilio_sms()` do the actual sending.

### `admin.rs` — the admin dashboard backend
- **`index()`** serves [admin.html](../src/admin.html) — the whole dashboard is one
  self-contained HTML file (Tailwind + Alpine.js + Chart.js + htmx loaded from CDNs). Open
  `http://localhost:3000/` in a browser to use it.
- The rest are JSON endpoints the dashboard calls to list users/requests/applications/tickets
  and to verify scribes, edit or delete records, and resolve tickets.
- **`create_ticket()`** is the one admin-module endpoint the *mobile app* calls (via
  `/api/support/create`) when a user submits the in-app support form.

### `ai.rs` — hall-ticket scanning
- **`parse_hall_ticket()`** receives a base64 image/PDF of an exam admit card from the app,
  sends it to **Google Gemini** with a strict prompt, and returns structured JSON
  (`subject`, `exam_date`, `exam_time`, `exam_venue`, `exam_type`, `student_name`, …).
- The student's request form uses this to **auto-fill** exam details instead of typing them.
- Includes retry-with-backoff for Gemini's occasional "high demand" 503s.

---

## 7. Configuration (`.env`)

The server reads these environment variables at startup (see `.env.example`):

| Variable | Used for |
| --- | --- |
| `PORT` | Which port to listen on (default 3000; the cloud host overrides it) |
| `DATABASE_URL` | `local.db` for local SQLite, or a `libsql://…turso.io` URL for cloud |
| `TURSO_AUTH_TOKEN` | Auth token for a remote Turso DB (empty for local) |
| `SMTP_PASSWORD` | Gmail app password for sending OTP / reset emails |
| `TWILIO_ACCOUNT_SID` / `TWILIO_AUTH_TOKEN` / `TWILIO_PHONE_NUMBER` | Sending OTP SMS |
| `GEMINI_API_KEY` | Google Gemini key for hall-ticket scanning |

> `.env` contains **real secrets** — it is (and must stay) git-ignored. `.env.example` is the
> committed template with the keys but no values.

---

## 8. Things worth knowing (honest caveats)

These aren't bugs that break the demo, but you should be aware of them before this goes to
real users:

- **Passwords are stored in plain text** in the `users` table (no hashing). Login compares raw
  strings. Should be replaced with a hash (e.g. Argon2/bcrypt) before production.
- **No real auth tokens / sessions.** A successful login just returns the user row; the app
  stores that object as its "session." There is no JWT and endpoints don't verify who's calling.
- **Admin endpoints are unauthenticated.** Anyone who can reach `/api/admin/*` (or open `/`)
  can list every user's personal data or delete records. Needs an admin login/guard.
- **Column names in `/api/query` are interpolated into SQL** (only table names are
  allow-listed). Values are safely parameterized, but crafted column names are an injection
  surface. Worth hardening (allow-list columns per table, or validate against the schema).

None of these block local testing — they're the top items for a security pass later.

---

## 9. Running & deploying

**Locally:**
```bash
cd "Anulekh - Axum"
cargo run                 # builds & starts on http://localhost:3000
```
- Admin dashboard → open `http://localhost:3000/`
- The mobile app points at this via `EXPO_PUBLIC_API_URL` in `Native-Mobile/.env`.

**In the cloud (Docker):** the `Dockerfile` builds a small release binary and runs it,
exposing port 3000. With `DATABASE_URL` set to a Turso URL, the same binary uses the cloud DB.

---

### TL;DR
- **`main.rs`** = the route table (URL → handler). Start there.
- The mobile app does almost everything through **one** endpoint, `POST /api/query`
  (`query.rs`) — a generic table gateway; `auth.rs` handles login/OTP, `ai.rs` scans hall
  tickets, `admin.rs` + `admin.html` are the web admin panel.
- **`db.rs` + `schema.sql`** define and open the database (local SQLite *or* cloud Turso).
- Secrets live in `.env`; the server needs Gmail/Twilio/Gemini keys for full functionality.
- Before production: hash passwords, add real auth, and guard the admin routes (see §8).
