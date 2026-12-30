FROM rust:1-bookworm AS backend-build

WORKDIR /app/backend
RUN apt-get update && apt-get install -y musl-tools && rm -rf /var/lib/apt/lists/*
RUN rustup target add x86_64-unknown-linux-musl

COPY backend/Cargo.toml backend/Cargo.lock ./
COPY backend/src/ src/
COPY backend/migrations migrations/
RUN cargo build --release --target x86_64-unknown-linux-musl
# The specs of the routes this binary serves (Caley's API, the wiki's), for the frontend build below.
RUN target/x86_64-unknown-linux-musl/release/caley --openapi > /app/openapi.json \
    && target/x86_64-unknown-linux-musl/release/caley --wiki-openapi > /app/wiki-openapi.json

# The program that draws the wiki's D2 diagrams (backend/d2, backend/src/diagrams.rs)
FROM golang:1.27-bookworm AS d2-build

WORKDIR /app/d2
COPY backend/d2/go.mod backend/d2/go.sum ./
RUN go mod download
COPY backend/d2/*.go backend/d2/licenses.sh ./
RUN CGO_ENABLED=0 GOOS=linux GOARCH=amd64 go build -trimpath -ldflags='-s -w' -o /caley-d2 . \
    && ./licenses.sh /licenses/caley-d2

FROM node:26-bookworm AS frontend-build

WORKDIR /app/frontend
COPY frontend/package.json frontend/package-lock.json ./
RUN npm ci
COPY frontend/ ./
# The pages are checked against the binary's own specs, not the committed copies (which may be stale).
COPY --from=backend-build /app/openapi.json /app/wiki-openapi.json ./
RUN npm run build

FROM scratch

COPY --from=backend-build /app/backend/target/x86_64-unknown-linux-musl/release/caley /caley
COPY --from=d2-build /caley-d2 /caley-d2
COPY --from=d2-build /licenses /licenses
COPY --from=frontend-build /app/frontend/dist /static

ENV STATIC_DIR=/static
EXPOSE 3000

ENTRYPOINT ["/caley"]
