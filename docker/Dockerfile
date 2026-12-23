# syntax=docker/dockerfile:1
# ticket-pilot in Docker (TP-164), optional: the default is still the host install (launchd / systemd).
# Build from the repository root: cd docker && docker compose up -d --build (also loads compose.override.yaml)
# No secrets in the image: GitHub / Asana tokens go to the data volume from the dashboard, agent logins to the home volume.

# web/dist (architecture-independent static assets; release.yml overrides web-dist via --build-context)
FROM --platform=$BUILDPLATFORM node:24-bookworm-slim AS web
WORKDIR /web
COPY web/package.json web/package-lock.json ./
RUN --mount=type=cache,target=/root/.npm \
    npm ci --no-audit --no-fund
COPY web/ ./
RUN npm run build

FROM scratch AS web-dist
COPY --from=web /web/dist /

FROM node:24-bookworm-slim
RUN --mount=type=cache,target=/var/cache/apt,sharing=locked \
    --mount=type=cache,target=/var/lib/apt/lists,sharing=locked \
    set -eux; \
    rm -f /etc/apt/apt.conf.d/docker-clean; \
    echo 'Binary::apt::APT::Keep-Downloaded-Packages "true";' > /etc/apt/apt.conf.d/keep-cache; \
    apt-get update; \
    apt-get install -y --no-install-recommends \
      python3 python3-venv git ca-certificates curl gnupg openssh-client procps zstd \
      build-essential pkg-config libssl-dev \
      libxkbcommon-dev libxkbcommon-x11-dev \
      libxcb1-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev \
      libx11-dev libx11-xcb-dev \
      libwayland-dev libvulkan-dev \
      libfontconfig1-dev libfreetype-dev \
      libsecret-1-dev libdbus-1-dev; \
    curl --proto '=https' --tlsv1.2 -fsSL \
      https://cli.github.com/packages/githubcli-archive-keyring.gpg \
      -o /usr/share/keyrings/githubcli-archive-keyring.gpg; \
    chmod 0644 /usr/share/keyrings/githubcli-archive-keyring.gpg; \
    echo "deb [arch=$(dpkg --print-architecture) signed-by=/usr/share/keyrings/githubcli-archive-keyring.gpg] https://cli.github.com/packages stable main" \
      > /etc/apt/sources.list.d/github-cli.list; \
    apt-get update; \
    apt-get install -y --no-install-recommends gh

# Stable Rust toolchain via SHA-256 verified rustup-init binary (Debian bookworm's apt rustc is too old for GPUI).
# Proxies stay in /usr/local/cargo/bin and toolchains in /usr/local/rustup (both root-owned, read-only for node)
# so mounting an existing tp-home volume at /home/node never hides them; runtime CARGO_HOME=/home/node/.cargo
# keeps crate caches writable by node. Override defaults via --build-arg or bump them in a PR to staging.
ARG RUSTUP_VERSION=1.29.4
ARG RUSTUP_INIT_SHA256_AMD64=dd881cd289f588cae10e098b675fe77e2dc66cba7246a2ef2381f33a0f363c13
ARG RUSTUP_INIT_SHA256_ARM64=62688ed6e38d7331725d3d7d6029811188350be85d74f07f6edf22929a8a9125
ARG RUST_TOOLCHAIN=stable
RUN set -eux; \
    dpkgArch="$(dpkg --print-architecture)"; \
    case "${dpkgArch##*-}" in \
        amd64) rustArch='x86_64-unknown-linux-gnu'; rustupSha256="${RUSTUP_INIT_SHA256_AMD64}" ;; \
        arm64) rustArch='aarch64-unknown-linux-gnu'; rustupSha256="${RUSTUP_INIT_SHA256_ARM64}" ;; \
        *) echo >&2 "unsupported architecture: ${dpkgArch}"; exit 1 ;; \
    esac; \
    curl --proto '=https' --tlsv1.2 -fsSL \
      "https://static.rust-lang.org/rustup/archive/${RUSTUP_VERSION}/${rustArch}/rustup-init" \
      -o /tmp/rustup-init; \
    echo "${rustupSha256} */tmp/rustup-init" | sha256sum -c -; \
    chmod 0755 /tmp/rustup-init; \
    RUSTUP_HOME=/usr/local/rustup CARGO_HOME=/usr/local/cargo \
      /tmp/rustup-init -y --no-modify-path --profile minimal \
        --default-toolchain "${RUST_TOOLCHAIN}" --default-host "${rustArch}" \
        --component clippy --component rustfmt; \
    rm -f /tmp/rustup-init; \
    chmod -R go-w,a+rX /usr/local/rustup /usr/local/cargo; \
    RUSTUP_HOME=/usr/local/rustup CARGO_HOME=/usr/local/cargo /usr/local/cargo/bin/rustc --version; \
    RUSTUP_HOME=/usr/local/rustup CARGO_HOME=/usr/local/cargo /usr/local/cargo/bin/cargo --version; \
    RUSTUP_HOME=/usr/local/rustup CARGO_HOME=/usr/local/cargo /usr/local/cargo/bin/cargo clippy --version; \
    RUSTUP_HOME=/usr/local/rustup CARGO_HOME=/usr/local/cargo /usr/local/cargo/bin/rustfmt --version

# Agent CLIs pinned via build ARGs for reproducible builds (override with --build-arg or bump in a PR to staging).
ARG CLAUDE_CODE_VERSION=2.1.357
ARG CODEX_VERSION=0.180.0
RUN --mount=type=cache,target=/root/.npm \
    set -eux; \
    corepack enable; \
    npm install -g --no-audit --no-fund \
      "@anthropic-ai/claude-code@${CLAUDE_CODE_VERSION}" \
      "@openai/codex@${CODEX_VERSION}"; \
    chmod -R go-w,a+rX /usr/local/lib/node_modules/@anthropic-ai /usr/local/lib/node_modules/@openai; \
    claude --version; \
    codex --version; \
    rm -rf /root/.claude /root/.claude.json /root/.codex

# Python lint/typecheck tools pinned in pyproject.toml [dependency-groups].dev.
# Installed outside /home/node so mounting an existing tp-home volume never hides them:
# ruff lives in /opt/py-dev (symlinked to /usr/local/bin/ruff), and pyright uses the
# image's Node 24 runtime directly (no runtime download, works on both amd64 and arm64).
COPY pyproject.toml /tmp/pyproject.toml
RUN --mount=type=cache,target=/root/.cache/pip \
    --mount=type=cache,target=/root/.npm \
    set -eux; \
    RUFF_VER="$(python3 -c 'import tomllib; deps = tomllib.load(open("/tmp/pyproject.toml", "rb"))["dependency-groups"]["dev"]; m = [d.split("==", 1)[1] for d in deps if d.startswith("ruff==")]; assert len(m) == 1, m; print(m[0])')"; \
    PYRIGHT_VER="$(python3 -c 'import tomllib; deps = tomllib.load(open("/tmp/pyproject.toml", "rb"))["dependency-groups"]["dev"]; m = [d.split("==", 1)[1] for d in deps if d.startswith("pyright==")]; assert len(m) == 1, m; print(m[0])')"; \
    python3 -m venv /opt/py-dev; \
    /opt/py-dev/bin/pip install --disable-pip-version-check "ruff==${RUFF_VER}"; \
    chmod -R go-w,a+rX /opt/py-dev; \
    ln -sf /opt/py-dev/bin/ruff /usr/local/bin/ruff; \
    npm install -g --no-audit --no-fund "pyright@${PYRIGHT_VER}"; \
    chmod -R go-w,a+rX /usr/local/lib/node_modules/pyright; \
    rm -f /tmp/pyproject.toml; \
    ruff --version; \
    pyright --version

# the image's non-root user is node (uid 1000); the volumes take these folders' owner when they are first created.
# tp mode docker (TP-165, docker/compose.override.yaml) builds with the host user's uid/gid and home path, so the
# host folders it mounts at the same paths (repos, worktrees) are the container user's own. The agents' folders exist
# so that a new home volume has them as the user's: tp mode agents mounts the host's agent settings into them read-only
# (TOOTHPASTE-141) and docker would otherwise make them root's, where the agents could not keep their own logins.
ARG TP_UID=1000
ARG TP_GID=1000
ARG TP_HOME=/home/node
ENV HOME=/home/node
RUN groupmod -o -g "$TP_GID" node && usermod -o -u "$TP_UID" -g "$TP_GID" node \
 && mkdir -p /opt/tp/data /home/node/tp-work/worktrees /home/node/tp-work/repos "$TP_HOME" \
 && for h in /home/node "$TP_HOME"; do (cd "$h" && mkdir -p .claude .codex .agents .gemini/config .gemini/antigravity-cli .cargo); done \
 && chown -R node:node /opt/tp /home/node "$TP_HOME"
COPY --chown=node:node . /opt/tp
COPY --from=web-dist --chown=node:node . /opt/tp/web/dist

ARG TP_RELEASE_VERSION
USER node
WORKDIR /opt/tp
ENV TP_RELEASE_VERSION=$TP_RELEASE_VERSION \
    TP_MODE=docker \
    TP_HOST=0.0.0.0 \
    TP_PORT=3032 \
    TP_LOG_DIR=/opt/tp/data/logs \
    TP_SECRETS_FILE=/opt/tp/data/secrets/secrets.json \
    PYTHONPATH=/opt/tp \
    RUSTUP_HOME=/usr/local/rustup \
    CARGO_HOME=/home/node/.cargo \
    PATH=/opt/tp/bin:/home/node/.cargo/bin:/usr/local/cargo/bin:/usr/local/bin:/usr/bin:/bin
EXPOSE 3032
CMD ["python3", "-P", "-m", "ticket_pilot.cli", "run"]
