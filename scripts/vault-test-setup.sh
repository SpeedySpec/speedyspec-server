#!/usr/bin/env bash
# Prepares a dev-mode Vault/OpenBao for the Secrets API's tests, and shows an operator the minimal setup:
#   - the Transit engine and one derived key, `speedyspec` (the runtime never creates keys);
#   - AppRole, a policy limited to the KV prefix and that key (`update`, never `create`, on Transit),
#     and a role `speedyspec` with that policy.
# Dev mode already mounts `secret/` as KV v2. Idempotent. Uses curl only.
#
#   SPEEDYSPEC_TEST_VAULT_ADDR   the server, e.g. http://127.0.0.1:18200
#   SPEEDYSPEC_TEST_VAULT_TOKEN  a root token (default: root)
set -euo pipefail

addr="${SPEEDYSPEC_TEST_VAULT_ADDR:?set SPEEDYSPEC_TEST_VAULT_ADDR}"
token="${SPEEDYSPEC_TEST_VAULT_TOKEN:-root}"

api() {
  local method="$1" path="$2" body="${3:-}"
  if [[ -n "$body" ]]; then
    curl -sS -o /dev/null -w '%{http_code}' -X "$method" -H "X-Vault-Token: $token" \
      -H 'Content-Type: application/json' --data "$body" "$addr/v1/$path"
  else
    curl -sS -o /dev/null -w '%{http_code}' -X "$method" -H "X-Vault-Token: $token" "$addr/v1/$path"
  fi
}

# Already enabled answers 400; that's fine.
api POST sys/mounts/transit '{"type":"transit"}' >/dev/null
api POST sys/auth/approle '{"type":"approle"}' >/dev/null
api POST transit/keys/speedyspec '{"derived":true}' >/dev/null

read -r -d '' policy <<'HCL' || true
path "secret/data/speedyspec/*" { capabilities = ["create", "read", "update", "delete"] }
path "secret/metadata/speedyspec/*" { capabilities = ["read", "list", "delete"] }
path "transit/encrypt/speedyspec" { capabilities = ["update"] }
path "transit/decrypt/speedyspec" { capabilities = ["update"] }
path "transit/rewrap/speedyspec" { capabilities = ["update"] }
path "transit/hmac/speedyspec/*" { capabilities = ["update"] }
HCL
body="$(printf '%s' "$policy" | python3 -c 'import json,sys; print(json.dumps({"policy": sys.stdin.read()}))')"
code="$(api PUT sys/policies/acl/speedyspec "$body")"
[[ "$code" == 2* ]] || { echo "vault-test-setup: writing the policy answered $code" >&2; exit 1; }
code="$(api POST auth/approle/role/speedyspec '{"token_policies":["speedyspec"],"token_ttl":"1h"}')"
[[ "$code" == 2* ]] || { echo "vault-test-setup: writing the role answered $code" >&2; exit 1; }
echo "vault-test-setup: transit key, policy and AppRole role 'speedyspec' are ready at $addr"
