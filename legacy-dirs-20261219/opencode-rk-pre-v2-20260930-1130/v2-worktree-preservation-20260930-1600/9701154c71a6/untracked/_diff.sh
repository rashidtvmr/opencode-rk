#!/bin/bash
G="/Users/mymac/Projects/opencode-rk-phase1-restored"
echo "=== DIFF claims ==="
git -C "$G" diff tasks/completion/claims.json 2>&1 | head -40
echo "=== IS claims committed in HEAD? ==="
git -C "$G" show HEAD:tasks/completion/claims.json 2>&1 | python3 -c "import sys,json; d=json.load(sys.stdin); print('rows in HEAD:', len(d['claims']))" 2>&1
echo "=== branch ==="
git -C "$G" branch -a 2>&1 | grep -i gap
echo "=== remote ==="
git -C "$G" remote -v 2>&1 | head
