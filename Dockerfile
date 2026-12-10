# Build Stage
FROM rust:bookworm AS builder

WORKDIR /app

# Install build dependencies
RUN apt-get update && apt-get install -y pkg-config libssl-dev && rm -rf /var/lib/apt/lists/*

# Copy source code and schema
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY Mailer ./Mailer
COPY schema.sql ./schema.sql
COPY docs ./docs
COPY ["Anulekh logo.png", "./Anulekh logo.png"]

# Build release binary
RUN cargo build --release

# Runtime Stage
FROM debian:bookworm-slim AS runtime

WORKDIR /app

# Install runtime dependencies (SSL certificates, SQLite libraries, networking)
RUN apt-get update && apt-get install -y ca-certificates libssl3 sqlite3 && rm -rf /var/lib/apt/lists/*

# Copy binary and schema from builder
COPY --from=builder /app/target/release/anulekh-axum /app/anulekh-axum
COPY schema.sql /app/schema.sql

# Create data directory for SQLite local.db
RUN mkdir -p /app/data

ENV PORT=3000
ENV DATABASE_URL=/app/data/local.db

EXPOSE 3000

CMD ["/app/anulekh-axum"]
