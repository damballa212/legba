#!/bin/bash
# Set GUILD_ID, DISCORD_ACCESS_TOKEN and API_ADMIN_TOKEN in the environment. BASE_URL is optional.
set +x
set -euo pipefail

fail() {
    printf '%s\n' "$1" >&2
    exit 1
}

[[ ${GUILD_ID:-} =~ ^[1-9][0-9]{0,19}$ ]] || fail 'Set a numeric GUILD_ID.'
[[ ${API_ADMIN_TOKEN:-} =~ ^[[:graph:]]+$ ]] || fail 'Set API_ADMIN_TOKEN without whitespace.'
[[ ${DISCORD_ACCESS_TOKEN:-} =~ ^[[:graph:]]+$ ]] || fail 'Set DISCORD_ACCESS_TOKEN to an owner OAuth access token without whitespace.'
export -n API_ADMIN_TOKEN DISCORD_ACCESS_TOKEN
base_url=${BASE_URL:-http://localhost:8080}
[[ $base_url =~ ^https://[a-zA-Z0-9.-]+(:[0-9]+)?/?$ ||
   $base_url =~ ^http://(localhost|127\.0\.0\.1)(:[0-9]+)?/?$ ]] ||
    fail 'Use an HTTPS origin or local HTTP origin for BASE_URL.'

# Read the header from stdin to keep the token out of process arguments.
response=$(
    printf 'Authorization: Bearer %s\nX-Discord-Access-Token: %s\n' "$API_ADMIN_TOKEN" "$DISCORD_ACCESS_TOKEN" |
        curl -q --silent --max-time 120 --header @- \
            --header 'Content-Type: application/json' \
            --data '{"analysis_type":"audit_analysis","max_tokens":1000,"temperature":0.7}' \
            --write-out '\n%{http_code}' \
            "${base_url%/}/guilds/$GUILD_ID/ai/analyze-audit"
) || fail 'Audit request failed.'

status=${response##*$'\n'}
[[ $status =~ ^[0-9]{3}$ ]] || fail 'Missing HTTP status.'
[[ $status == 2?? ]] || fail "Audit request failed (HTTP $status)."
printf '%s' "${response%$'\n'*}" | jq -es '
    length == 1 and (.[0] |
        .error == null and
        (.analysis.analysis | type == "string" and test("\\S")) and
        (.audit_summary.total_findings | type == "number"))
' >/dev/null 2>&1 || fail 'Invalid audit response. Check the API and jq installation.'

printf 'Audit analysis succeeded (HTTP %s).\n' "$status"
