#!/usr/bin/env bash
# proxy-tunnel.sh — 临时 ECS 的 SSH SOCKS 隧道管理（发版代理）。
# 用法:
#   bash proxy-tunnel.sh        # 起隧道（已在跑则跳过）
#   bash proxy-tunnel.sh --down # 收隧道
# 凭据: deploy/.env 的 RELEASE_PROXY_SSH（账号@IP）。密码登录请手工 ssh 起隧道，
#       本脚本只走密钥（推荐 ECS 创建时注入公钥）。
set -uo pipefail
WORKSPACE="${WORKSPACE:-$(cd "$(dirname "$0")/../.." && pwd)}"
ENVF="$WORKSPACE/phimint/deploy/.env"
PORT=$(grep '^RELEASE_PROXY=' "$ENVF" 2>/dev/null | tail -1 | sed 's/.*://')
PORT=${PORT:-2222}

if [ "${1:-}" = "--down" ]; then
  pkill -f "ssh .*-D ${PORT}" 2>/dev/null && echo "tunnel down" || echo "tunnel 本就没起"
  exit 0
fi

if nc -z 127.0.0.1 "${PORT}" 2>/dev/null; then
  echo "tunnel 已在跑（127.0.0.1:${PORT}）"
  exit 0
fi

TARGET=$(grep '^RELEASE_PROXY_SSH=' "$ENVF" 2>/dev/null | tail -1 | cut -d= -f2-)
if [ -z "${TARGET}" ]; then
  echo "✗ deploy/.env 未配 RELEASE_PROXY_SSH（账号@IP）"; exit 1
fi

ssh -f -C -N -D "${PORT}" -o ConnectTimeout=8 -o BatchMode=yes "${TARGET}" 2>/dev/null \
  && sleep 1 && nc -z 127.0.0.1 "${PORT}" && echo "tunnel up（${TARGET} → 127.0.0.1:${PORT}）" \
  || { echo "✗ 密钥隧道起不来——若 ECS 是密码登录，请手工跑: ssh -C -N -D ${PORT} ${TARGET}"; exit 1; }
