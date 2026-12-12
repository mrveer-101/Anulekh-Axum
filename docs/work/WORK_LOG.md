# Backend work log — December 2026

Backend (Rust/Axum) changes made alongside the app work. Full story, Google Cloud setup and open items:
`Native-Mobile/docs/work/` (WORK_LOG.md, GOOGLE_SIGN_IN.md, DEV_AND_RELEASE.md).

## Commits (branch `chore/cleanup`, based on `main` `4913aee`; local, not pushed yet)

| Commit | Change |
|---|---|
| `1f648c6` | Removed the unused root `Anulekh logo.png` (+ its Dockerfile `COPY` line — the served logo is `src/assets/logo.png`) and the outdated `docs/architecture.md` (see `docs/codebase/API.md`). |
| `b43904b` | `POST /api/auth/google-login` hardened: token audience must be in `GOOGLE_CLIENT_IDS`, Google issuer, verified email; refuses all Google sign-in when the variable is unset (503). New Google account without a role → `428 ROLE_REQUIRED`; invalid roles rejected; new Google users start `unverified` (were auto-approved). |
| `b108c7e` | Accepts the web app's Google **access token** as well as the Android **ID token**; both verified with Google's `tokeninfo`; display name from `userinfo` for web sign-ins. |

## New configuration

| Variable | Where | Value |
|---|---|---|
| `GOOGLE_CLIENT_IDS` | Render → anulekh-axum → Environment, and local `.env` | `230556106549-32qd7fsj7u93hda8l3oiitah5amhcn5i.apps.googleusercontent.com` (Anulekh Web client; public) |

Documented in `.env.example`, `render.yaml` and `docs/codebase/API.md`.

## Deploy checklist

1. Set `GOOGLE_CLIENT_IDS` on Render (safe to set before the new code is live).
2. Push `chore/cleanup`, open a PR into the branch Render deploys from, merge → Render redeploys.
3. Check: `https://anulekh-axum.onrender.com/api/system/version` answers; Google sign-in from the app works;
   a new Google account is asked "Student or Scribe?" and starts unverified.

## Local development

```bash
cd "Anulekh - Axum"
DATABASE_URL=local.db TURSO_AUTH_TOKEN= cargo run    # never point local runs at the live Turso DB
```
`target/` (6.4 GB build cache) was deleted on 11 Dec; the first build afterwards takes a few minutes.

## Known issues still open (security)

- Test password shortcut in `auth.rs` (`pass` / `Aditya@3205` treated as equal) — remove.
- Passwords stored in plain text; no session tokens; `/api/query` has no auth.
- See `docs/thingslefttodo.md`.
