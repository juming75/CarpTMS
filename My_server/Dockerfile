FROM rust:1.70 as builder

WORKDIR /app

COPY . .

RUN cargo build --release

FROM debian:bullseye-slim

RUN useradd -m -u 1000 carptms

WORKDIR /app

COPY --from=builder /app/target/release/carptms_server .

RUN chown -R carptms:carptms /app

USER carptms

EXPOSE 8082

CMD ["./carptms_server"]
