#!/bin/bash
G="/Users/mymac/Projects/opencode-rk-phase1-restored"
echo "=== claims.json at HEAD (2185d33) ==="
git -C "$G" show HEAD:tasks/completion/claims.json 2>&1 | python3 -c "
import sys,json
d=json.load(sys.stdin)
print('rows in HEAD:', len(d['claims']))
print('GAP-ENTERPRISE:', 'GAP-ENTERPRISE-34-W1' in d['claims'])
print('GAP-OPERATIONS:', 'GAP-OPERATIONS-34-W1' in d['claims'])
print('CUSTOM-PROVIDER-CONFIG-E2E-W1:', 'CUSTOM-PROVIDER-CONFIG-E2E-W1' in d['claims'])
"
echo "=== claims.json at a84a054 (source) ==="
git -C "$G" show a84a054:tasks/completion/claims.json 2>&1 | python3 -c "
import sys,json
d=json.load(sys.stdin)
print('rows in a84a054:', len(d['claims']))
print('GAP-ENTERPRISE:', 'GAP-ENTERPRISE-34-W1' in d['claims'])
print('GAP-OPERATIONS:', 'GAP-OPERATIONS-34-W1' in d['claims'])
print('CUSTOM-PROVIDER-CONFIG-E2E-W1:', 'CUSTOM-PROVIDER-CONFIG-E2E-W1' in d['claims'])
"
echo "=== claims.json at f21a01e (base) ==="
git -C "$G" show f21a01e:tasks/completion/claims.json 2>&1 | python3 -c "
import sys,json
d=json.load(sys.stdin)
print('rows in f21a01e:', len(d['claims']))
print('GAP-ENTERPRISE:', 'GAP-ENTERPRISE-34-W1' in d['claims'])
print('GAP-OPERATIONS:', 'GAP-OPERATIONS-34-W1' in d['claims'])
" 2>&1
echo "=== working tree claims ==="
python3 -c "
import json
d=json.load(open('$G/tasks/completion/claims.json'))
print('rows in working tree:', len(d['claims']))
print('GAP-ENTERPRISE:', 'GAP-ENTERPRISE-34-W1' in d['claims'])
print('GAP-OPERATIONS:', 'GAP-OPERATIONS-34-W1' in d['claims'])
print('CUSTOM-PROVIDER-CONFIG-E2E-W1:', 'CUSTOM-PROVIDER-CONFIG-E2E-W1' in d['claims'])
" 2>&1
