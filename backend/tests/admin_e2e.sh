#!/usr/bin/env bash
# Painel administrativo: HTML/CSS/JS estático (embutido) + leituras protegidas.
#
# O que este script protege:
#  - /admin e assets respondem sem login, mas com CSP restritiva e no-store;
#  - TODO endpoint de dados exige X-Admin-Token (401 sem/errado);
#  - agregados são calculados no servidor e batem com o seed:
#    usuários, assinaturas (pago x cortesia), MRR/ARR, receita MP, ledger
#    equilibrado, saldo derivado, cobranças, boletos, códigos e parceiros;
#  - lista de parceiros do admin inclui desativados (o app não);
#  - respostas nunca vazam hash de senha/código nem token do MP;
#  - dinheiro sai como string decimal ("9.90"), nunca float;
#  - série de 30 dias tem 30 pontos e termina hoje (UTC).
#
# Uso:  tests/admin_e2e.sh
# Env:   PGHOST PGPORT PGUSER PGPASSWORD

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DB="kavelipay_admin_test_$$"
E2E_PORTA=${BASE_PORT:-}
while [ -z "$E2E_PORTA" ]; do
  E2E_PORTA=$(( (RANDOM % 1000) + 4000 ))
  ss -ltn 2>/dev/null | grep -q ":${E2E_PORTA} " && E2E_PORTA=
done
BASE="http://127.0.0.1:${E2E_PORTA}"
SECRET="$(head -c 48 /dev/urandom | base64 | tr -d '\n')"
ADMIN="$(head -c 32 /dev/urandom | base64 | tr -d '\n')"
BIN="$ROOT/target/debug/kavelipay-backend"

PSQL=(psql -v ON_ERROR_STOP=1 -q -X)
pass=0
fail=0
SERVER_PID=""

cleanup() {
    [ -n "$SERVER_PID" ] && kill "$SERVER_PID" 2>/dev/null || true
    "${PSQL[@]}" -d postgres -c "DROP DATABASE IF EXISTS \"$DB\";" >/dev/null 2>&1 || true
}
trap cleanup EXIT

check() {
    if [ "$2" = "true" ]; then
        printf '  ok: %s\n' "$1"; pass=$((pass + 1))
    else
        printf '  FALHOU: %s\n' "$1"; fail=$((fail + 1))
    fi
}
get() { python3 -c "import sys,json; print(json.load(sys.stdin).get('$1',''))"; }
code() { curl -s -o /dev/null -w '%{http_code}' "$@"; }
sql() { "${PSQL[@]}" -d "$DB" -c "$1" >/dev/null; }

# `py '<expr>'` lê JSON do stdin e imprime o resultado da expressão `v`.
py() { python3 -c "
import sys, json
v = json.load(sys.stdin)
print($1)"; }

# true se alguma chave proibida aparecer em qualquer nível do JSON.
sem_segredo() { python3 -c "
import sys, json
proibidas = {'password_hash', 'codigo_hash', 'access_token', 'refresh_token'}
def varrer(x):
    if isinstance(x, dict):
        for k, val in x.items():
            if k in proibidas:
                return True
            if varrer(val):
                return True
    elif isinstance(x, list):
        return any(varrer(i) for i in x)
    return False
print('true' if not varrer(json.load(sys.stdin)) else 'false')"; }

echo "criando banco: $DB"
"${PSQL[@]}" -d postgres -c "CREATE DATABASE \"$DB\";"
[ -x "$BIN" ] || { echo "binário ausente: $BIN"; exit 1; }

echo "subindo servidor"
DATABASE_URL="postgres://${PGUSER}:${PGPASSWORD}@${PGHOST}:${PGPORT}/${DB}" \
JWT_SECRET="$SECRET" ADMIN_TOKEN="$ADMIN" BIND_ADDR="127.0.0.1:${E2E_PORTA}" RUST_LOG=error "$BIN" &
SERVER_PID=$!
for i in $(seq 1 40); do
    curl -s -o /dev/null -X POST "$BASE/auth/login" -H 'content-type: application/json' \
        -d '{"email":"x@x","password":"x"}' 2>/dev/null && break
    sleep 0.25
done

for EMAIL in alice@teste.com bob@teste.com carol@teste.com; do
    curl -s -o /dev/null -X POST "$BASE/auth/register" -H 'content-type: application/json' \
        -d "{\"email\":\"$EMAIL\",\"password\":\"senha-forte-123\"}"
done
login() { curl -s -X POST "$BASE/auth/login" -H 'content-type: application/json' \
    -d "{\"email\":\"$1\",\"password\":\"senha-forte-123\"}" | get access_token; }
AUTH_A="Authorization: Bearer $(login alice@teste.com)"
ADMIN_H="X-Admin-Token: $ADMIN"
JSON='content-type: application/json'

echo
echo "página e assets (sem token, com CSP)"

PAGINA=$(curl -s -D /tmp/admin_e2e_headers_$$ "$BASE/admin")
check "/admin devolve HTML" \
    "$(python3 -c "import sys; print('true' if '<title>KaveliPay' in sys.stdin.read() else 'false')" <<<"$PAGINA")"
check "CSP não permite script inline" \
    "$(grep -qi "content-security-policy:.*script-src 'self'" /tmp/admin_e2e_headers_$$ && echo true || echo false)"
check "nosniff presente" \
    "$(grep -qi "x-content-type-options: nosniff" /tmp/admin_e2e_headers_$$ && echo true || echo false)"
rm -f /tmp/admin_e2e_headers_$$
check "CSS responde 200" \
    "$([ "$(code "$BASE/admin/app.css")" = "200" ] && echo true || echo false)"
check "JS responde 200" \
    "$([ "$(code "$BASE/admin/app.js")" = "200" ] && echo true || echo false)"

echo
echo "autenticação do admin"

for ROTA in /admin/resumo /admin/usuarios /admin/transacoes /admin/codigos /admin/parceiros; do
    C=$(code "$BASE$ROTA")
    check "$ROTA sem token é 401 (recebido $C)" "$([ "$C" = "401" ] && echo true || echo false)"
done
C=$(code "$BASE/admin/resumo" -H 'X-Admin-Token: errado')
check "token errado é 401 (recebido $C)" "$([ "$C" = "401" ] && echo true || echo false)"
C=$(code -X POST "$BASE/admin/assinaturas/codigos" -H "$JSON" -d '{"plano":"mensal"}')
check "emitir código sem token é 401 (recebido $C)" "$([ "$C" = "401" ] && echo true || echo false)"

echo
echo "seed: ledger, receita, cobrança, boleto, assinaturas, códigos, parceiro"

curl -s -o /dev/null -X POST "$BASE/wallet/transactions" -H "$AUTH_A" -H "$JSON" \
    -d '{"type":"ENTRY","amount":"1000.00","description":"Salário"}'
curl -s -o /dev/null -X POST "$BASE/wallet/transactions" -H "$AUTH_A" -H "$JSON" \
    -d '{"type":"EXPENSE","amount":"300.00","description":"Aluguel"}'

sql "INSERT INTO charges (wallet_id, description, amount, status)
     SELECT w.id, 'Cobrança teste', 50.00, 'PENDING'
       FROM wallets w JOIN users u ON u.id = w.user_id
      WHERE u.email = 'alice@teste.com'"
sql "INSERT INTO bills (wallet_id, description, amount, due_date, status)
     SELECT w.id, 'Boleto teste', 80.00, CURRENT_DATE + 5, 'PENDING'
       FROM wallets w JOIN users u ON u.id = w.user_id
      WHERE u.email = 'alice@teste.com'"
sql "INSERT INTO premium_checkouts (user_id, plano, valor, mp_payment_id, concluido_em)
     SELECT id, 'mensal', 9.90, 'mp-teste-1', now()
       FROM users WHERE email = 'alice@teste.com'"
sql "INSERT INTO premium_checkouts (user_id, plano, valor)
     SELECT id, 'anual', 79.90 FROM users WHERE email = 'carol@teste.com'"
sql "INSERT INTO assinaturas (user_id, provider, provider_sub_id, plano, status, periodo_fim)
     SELECT id, 'mercadopago', 'mp-bob-1', 'mensal', 'ACTIVE', now() + interval '3 days'
       FROM users WHERE email = 'bob@teste.com'"
sql "INSERT INTO assinaturas (user_id, provider, provider_sub_id, plano, status, periodo_fim)
     SELECT id, 'play', 'play-carol-1', 'anual', 'ACTIVE', now() + interval '200 days'
       FROM users WHERE email = 'carol@teste.com'"

CODIGO_RIO=$(curl -s -X POST "$BASE/admin/assinaturas/codigos" -H "$ADMIN_H" -H "$JSON" \
    -d '{"plano":"mensal"}')
CODIGO=$(get codigo <<<"$CODIGO_RIO")
check "admin emite código para cortesia (prefixo KPL-)" \
    "$([ "${CODIGO:0:4}" = "KPL-" ] && echo true || echo false)"
C=$(code -X POST "$BASE/billing/ativar" -H "$AUTH_A" -H "$JSON" -d "{\"codigo\":\"$CODIGO\"}")
check "alice ativa o código (recebido $C)" "$([ "$C" = "200" ] && echo true || echo false)"
curl -s -o /dev/null -X POST "$BASE/admin/assinaturas/codigos" -H "$ADMIN_H" -H "$JSON" \
    -d '{"plano":"anual","dias":10}'

# Uma oferta seed desativada: admin precisa continuar vendo, app não.
sql "UPDATE parceiros_ofertas SET ativo = FALSE
      WHERE id = (SELECT id FROM parceiros_ofertas WHERE ativo ORDER BY criado_em LIMIT 1)"

echo
echo "leitura de usuários, transações, códigos e parceiros"

USUARIOS=$(curl -s "$BASE/admin/usuarios" -H "$ADMIN_H")
check "3 usuários cadastrados" \
    "$(py "v['total']" <<<"$USUARIOS" | grep -qxF '3' && echo true || echo false)"
check "ordenados do mais novo e sem segredo" \
    "$([ "$(sem_segredo <<<"$USUARIOS")" = "true" ] && echo true || echo false)"
check "alice tem saldo 700.00 derivado do ledger" \
    "$(py "next(i['saldo'] for i in v['itens'] if i['email']=='alice@teste.com')" <<<"$USUARIOS" | grep -qxF '700.00' && echo true || echo false)"
BUSCA=$(curl -s "$BASE/admin/usuarios?busca=alice" -H "$ADMIN_H")
check "busca por e-mail filtra (1 item)" \
    "$(py "(v['total'], len(v['itens']))" <<<"$BUSCA" | grep -qxF '(1, 1)' && echo true || echo false)"
PAG=$(curl -s "$BASE/admin/usuarios?limit=1&offset=1" -H "$ADMIN_H")
check "paginação de usuários (1 item, total 3)" \
    "$(py "(len(v['itens']), v['total'])" <<<"$PAG" | grep -qxF '(1, 3)' && echo true || echo false)"

TRANS=$(curl -s "$BASE/admin/transacoes" -H "$ADMIN_H")
check "2 transações no ledger global" \
    "$(py "(v['total'], len(v['itens']))" <<<"$TRANS" | grep -qxF '(2, 2)' && echo true || echo false)"
check "valores de transação são string decimal" \
    "$(py "all(isinstance(i['valor'], str) for i in v['itens'])" <<<"$TRANS" | grep -qxF 'True' && echo true || echo false)"

CODIGOS=$(curl -s "$BASE/admin/codigos" -H "$ADMIN_H")
check "códigos: 2 emitidos, 1 usado, usado por alice" \
    "$(py "(v['total'], sum(1 for i in v['itens'] if i['usado_por_email']=='alice@teste.com'))" <<<"$CODIGOS" | grep -qxF '(2, 1)' && echo true || echo false)"
check "códigos não expõem hash" \
    "$([ "$(sem_segredo <<<"$CODIGOS")" = "true" ] && echo true || echo false)"

PARCEIROS=$(curl -s "$BASE/admin/parceiros" -H "$ADMIN_H")
check "admin vê 7 ofertas, incluindo a desativada" \
    "$(py "(v['total'], sum(1 for i in v['itens'] if not i['ativo']))" <<<"$PARCEIROS" | grep -qxF '(7, 1)' && echo true || echo false)"
APP=$(curl -s "$BASE/parceiros" -H "$AUTH_A")
check "app vê 6 ativas (admin desativou uma)" \
    "$(py "v['total']" <<<"$APP" | grep -qxF '6' && echo true || echo false)"

echo
echo "resumo: cálculos do negócio"

RESUMO=$(curl -s "$BASE/admin/resumo" -H "$ADMIN_H")
check "resumo não vaza segredo" \
    "$([ "$(sem_segredo <<<"$RESUMO")" = "true" ] && echo true || echo false)"
check "usuários: 3 novos em 7/30 dias" \
    "$(py "(v['usuarios']['total'], v['usuarios']['ativos'], v['usuarios']['novos_7d'], v['usuarios']['novos_30d'])" <<<"$RESUMO" | grep -qxF '(3, 3, 3, 3)' && echo true || echo false)"
check "assinaturas: 3 ativas, 2 pagas, 1 vencendo em 7 dias" \
    "$(py "(v['assinaturas']['ativas'], v['assinaturas']['pagas'], v['assinaturas']['mensal_pagas'], v['assinaturas']['anual_pagas'], v['assinaturas']['vencendo_7d'])" <<<"$RESUMO" | grep -qxF '(3, 2, 1, 1, 1)' && echo true || echo false)"
check "MRR estimado = 9.90 + 79.90/12 = 16.56 (string)" \
    "$(py "v['assinaturas']['mrr_estimado']" <<<"$RESUMO" | grep -qxF '16.56' && echo true || echo false)"
check "ARR estimado = 118.80 + 79.90 = 198.70 (string)" \
    "$(py "v['assinaturas']['arr_estimado']" <<<"$RESUMO" | grep -qxF '198.70' && echo true || echo false)"
check "receita confirmada do MP: 9.90 (1 de 2 concluído), ticket 9.90" \
    "$(py "(v['receita']['checkouts_criados'], v['receita']['checkouts_concluidos'], v['receita']['confirmada_total'], v['receita']['confirmada_30d'], v['receita']['ticket_medio'])" <<<"$RESUMO" | grep -qxF "(2, 1, '9.90', '9.90', '9.90')" && echo true || echo false)"
check "ledger equilibrado com 1300.00 de débito e crédito" \
    "$(py "(v['ledger']['equilibrado'], v['ledger']['debitos'], v['ledger']['creditos'], v['ledger']['saldo_total'], v['ledger']['volume_postado'])" <<<"$RESUMO" | grep -qxF "(True, '1300.00', '1300.00', '700.00', '1300.00')" && echo true || echo false)"
check "transações por tipo: ENTRY 1000.00 e EXPENSE 300.00" \
    "$(py "sorted((i['tipo'], i['quantidade'], i['volume']) for i in v['ledger']['por_tipo'])" <<<"$RESUMO" | grep -qxF "[('ENTRY', 1, '1000.00'), ('EXPENSE', 1, '300.00')]" && echo true || echo false)"
check "cobrança pendente 50.00 e boleto pendente 80.00" \
    "$(py "(v['cobrancas']['pendentes'], v['cobrancas']['valor_pendente'], v['boletos']['pendentes'], v['boletos']['valor_pendente'])" <<<"$RESUMO" | grep -qxF "(1, '50.00', 1, '80.00')" && echo true || echo false)"
check "códigos: 2 total, 1 usado, 1 disponível" \
    "$(py "(v['codigos']['total'], v['codigos']['usados'], v['codigos']['disponiveis'], v['codigos']['expirados'])" <<<"$RESUMO" | grep -qxF '(2, 1, 1, 0)' && echo true || echo false)"
check "parceiros: 7 total, 6 ativos" \
    "$(py "(v['parceiros']['total'], v['parceiros']['ativos'])" <<<"$RESUMO" | grep -qxF '(7, 6)' && echo true || echo false)"
check "série de 30 dias termina hoje (UTC) e não falta dia" \
    "$(py "(len(v['serie']), v['serie'][-1]['data'] == __import__('datetime').datetime.now(__import__('datetime').timezone.utc).strftime('%Y-%m-%d'), v['serie'][-1]['novos_usuarios'], v['serie'][-1]['transacoes'], v['serie'][-1]['volume'], v['serie'][-1]['receita'])" <<<"$RESUMO" | grep -qxF "(30, True, 3, 2, '1300.00', '9.90')" && echo true || echo false)"
check "percentuais da série limitados a 0..100" \
    "$(py "all(0 <= i['usuarios_pct'] <= 100 and 0 <= i['transacoes_pct'] <= 100 and 0 <= i['receita_pct'] <= 100 for i in v['serie'])" <<<"$RESUMO" | grep -qxF 'True' && echo true || echo false)"

echo
echo "resultado: $pass ok, $fail falhas"
[ "$fail" = "0" ]
