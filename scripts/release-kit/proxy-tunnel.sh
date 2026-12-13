#!/usr/bin/env bash
# proxy-tunnel.sh — 临时 ECS 的 SSH SOCKS 隧道管理（发版代理）。
# 用法:
#   bash proxy-tunnel.sh        # 起隧道（已在跑则跳过）
#   bash proxy-tunnel.sh --down # 收隧道
# 凭据: deploy/.env
#   RELEASE_PROXY_SSH=root@47.84.113.211   # 账号@IP（临时 ECS，发完即弃）
#   RELEASE_PROXY_SSH_PASS=xxx             # 密码（可选；配了就密码登录，不配走密钥）
#   RELEASE_PROXY=socks5h://127.0.0.1:2222 # 本地 SOCKS 端口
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
PASS=$(grep '^RELEASE_PROXY_SSH_PASS=' "$ENVF" 2>/dev/null | tail -1 | cut -d= -f2-)
if [ -z "${TARGET}" ]; then
  echo "✗ deploy/.env 未配 RELEASE_PROXY_SSH（账号@IP）"; exit 1
fi

SSH_OPTS=(-f -C -N -D "${PORT}" -o ConnectTimeout=8 -o StrictHostKeyChecking=accept-new)

if [ -n "${PASS}" ]; then
  # 密码登录：sshpass 优先，macOS 自带 expect 兜底
  if command -v sshpass >/dev/null 2>&1; then
    SSHPASS="${PASS}" sshpass -e ssh "${SSH_OPTS[@]}" "${TARGET}" 2>/dev/null
  else
    EXPECT_PASS="${PASS}" expect -c "
      set timeout 15
      spawn ssh ${SSH_OPTS[*]} ${TARGET}
      expect {
        \"*assword*\" { send -- \"\$env(EXPECT_PASS)\r\"; exp_continue }
        eof
      }
    " >/dev/null 2>&1
  fi
else
  ssh "${SSH_OPTS[@]}" -o BatchMode=yes "${TARGET}" 2>/dev/null
fi

sleep 1
if nc -z 127.0.0.1 "${PORT}" 2>/dev/null; then
  echo "tunnel up（${TARGET} → 127.0.0.1:${PORT}）"
else
  echo "✗ 隧道起不来——核对 RELEASE_PROXY_SSH / 密码，或手工: ssh -C -N -D ${PORT} ${TARGET}"; exit 1
fi
