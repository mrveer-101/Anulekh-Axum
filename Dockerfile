FROM rust:1.80-slim AS builder
WORKDIR /app
COPY Cargo.toml .
# Trick to cache dependencies
RUN mkdir src && echo "fn main() {}" > src/main.rs && cargo build --release && rm -rf src
COPY src ./src
COPY schema.sql .
RUN cargo build --release

FROM debian:bookworm-slim
WORKDIR /app
COPY --from=builder /app/target/release/anulekh-axum .
COPY schema.sql .
EXPOSE 3000
CMD ["./anulekh-axum"]
