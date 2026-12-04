# The stand-ins of the end-to-end example (an identity provider and a vpay, in one process): a static musl binary on
# distroless/static, non-root, built as the service's image is (docker/adam-treasury/Dockerfile, ADR 0006).
#
# Built from the repository root (the context is `.`), which `compose.yaml` does:
#
#   docker build -f examples/end-to-end/Dockerfile .
#
# The pins are the service image's, by tag and digest, read from Docker Hub and gcr.io on 2026-11-27 (*verified*,
# see that Dockerfile). Move them together. **Test code**: this image is for the example, never for a deployment.

ARG RUST_IMAGE=rust:1.98.1-alpine3.24@sha256:7cc1c22d77d9432f7fe012a70e6d3e555af54c2a6832700ed7d553f1769ae89f
ARG RUNTIME_IMAGE=gcr.io/distroless/static-debian12:nonroot@sha256:afa5c872c891853ca7fcf1f12c3edb23f7eeef36189728842dd51042ff57f7ab

FROM ${RUST_IMAGE} AS builder
ARG TARGETARCH
ENV RUSTFLAGS="-C target-feature=+crt-static"
WORKDIR /src
RUN case "${TARGETARCH}" in \
      amd64) echo x86_64-unknown-linux-musl ;; \
      arm64) echo aarch64-unknown-linux-musl ;; \
      *) echo "unsupported architecture: ${TARGETARCH}" >&2; exit 1 ;; \
    esac > /rust-target \
    && rustup target add "$(cat /rust-target)"
COPY . .
RUN cargo build --release --locked --target "$(cat /rust-target)" --package adam-treasury-example --bin stand-ins \
    && install -D -m 0755 "target/$(cat /rust-target)/release/stand-ins" /out/stand-ins

FROM ${RUNTIME_IMAGE} AS runtime
COPY --from=builder /out/stand-ins /usr/local/bin/stand-ins
USER 65532:65532
EXPOSE 9100 9200 9300
ENTRYPOINT ["/usr/local/bin/stand-ins"]
