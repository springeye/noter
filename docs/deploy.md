# Self-hosting noter (Docker Compose)

One-command self-hosted deployment of the noter server (accounts + file sync
API) with PostgreSQL. Requires Docker Engine (Compose v2 built in).

## Quick start

```sh
# 1. Create an .env next to docker-compose.yml (or export the vars):
cat > .env <<'EOF'
POSTGRES_PASSWORD=<strong-password>
NOTER_JWT_SECRET=<random-64-hex>       # e.g. openssl rand -hex 32
NOTER_CORS_ORIGINS=https://noter.example.com   # comma-separated; empty = disable CORS; unset = allow all (dev)
EOF

# 2. Build & start:
docker compose up -d --build

# 3. Verify:
curl http://127.0.0.1:18080/healthz    # -> ok
```

The server listens on port 18080. Schema is created idempotently at startup;
no migration step is needed.

## Environment variables

Same variables as documented in the root README "Server" section; the compose
file passes them through from `.env` or your shell:

| Variable | Default | Purpose |
|---|---|---|
| `POSTGRES_PASSWORD` | `noter` | PostgreSQL password (used by both `noter-pg` and `NOTER_DATABASE_URL`) |
| `NOTER_JWT_SECRET` | *(required in compose — container refuses to start without it)* | JWT HS256 signing secret; set a real random value in production |
| `NOTER_CORS_ORIGINS` | unset | Comma-separated allowed origins for Web clients; empty string disables CORS entirely; unset allows all (dev only) |
| `NOTER_MAX_FILE_SIZE` | `5242880` (5 MB) | Max accepted file size per push entry, in bytes |
| `NOTER_RATE_LIMIT` | `60` | Max push requests per user per 60 s; excess returns 429 |

Fixed inside the container (rarely changed): `NOTER_ADDR=0.0.0.0:18080`,
`NOTER_DATA_DIR=/data`.

## Data & volumes

| Volume | Contents |
|---|---|
| `noter-data` | Uploaded file contents (`/data/<user_id>/<path>`) |
| `noter-pg-data` | PostgreSQL data (accounts + file metadata index) |

### Backup

```sh
# metadata database
docker compose exec noter-pg pg_dump -U noter noter > noter-pg-$(date +%F).sql

# file contents volume
docker run --rm -v noter_noter-data:/data -v "$PWD:/backup" \
  alpine tar czf /backup/noter-data-$(date +%F).tar.gz -C /data .
```

Restore: pipe the SQL dump into `docker compose exec -T noter-pg psql -U noter noter`
and untar the archive into the `noter-data` volume.

### Upgrade

```sh
git pull
docker compose up -d --build     # rebuilds the image, keeps both volumes
```

Schema changes are applied idempotently (`CREATE TABLE IF NOT EXISTS`) at
startup; destructive migrations (if any) will be called out in release notes —
back up first.

## Reverse proxy (TLS termination)

The server itself speaks plain HTTP; terminate TLS at a reverse proxy. Nginx
minimal example:

```nginx
location / {
    proxy_pass http://127.0.0.1:18080;
    proxy_set_header Host $host;
}
```

Use certbot / your ACME client for certificates. If you serve the noter Web
(wasm) client from another origin, add that origin to `NOTER_CORS_ORIGINS`.
