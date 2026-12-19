#!/bin/bash
# Integration script for GAP-MANIFESTS-34-W1
W="/private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/integration-gap-manifests-w1"
G="/Users/mymac/Projects/opencode-rk-phase1-restored"

echo "=== STATE in worktree ==="
git -C "$W" log --oneline -5 2>&1 | head
echo "=== STATE in restored main repo ==="
git -C "$G" log --oneline -5 2>&1 | head
echo "=== CHERRY PICK HEAD (restored) ==="
git -C "$G" rev-parse CHERRY_PICK_HEAD 2>&1 || echo "none"
echo "=== STATUS (restored) ==="
git -C "$G" status --short 2>&1 | head -30
echo "=== CLAIMS (restored) ==="
python3 -c "import json; d=json.load(open('$G/tasks/completion/claims.json')); print('ENTERPRISE:', 'GAP-ENTERPRISE-34-W1' in d['claims']); print('OPERATIONS:', 'GAP-OPERATIONS-34-W1' in d['claims']); print('rows:', len(d['claims']))" 2>&1
