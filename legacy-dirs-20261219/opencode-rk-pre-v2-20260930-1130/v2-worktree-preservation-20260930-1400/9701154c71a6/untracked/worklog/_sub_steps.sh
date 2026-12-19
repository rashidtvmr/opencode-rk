#!/bin/bash
set -e
W=/private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/integration-gap-manifests-w1
cd "$W"

echo "=== HEAD ==="
git log --oneline -3

echo "=== CLAIMS CHECK ==="
python3 -c "import json; d=json.load(open('tasks/completion/claims.json')); print('ENTERPRISE:', 'GAP-ENTERPRISE-34-W1' in d['claims']); print('OPERATIONS:', 'GAP-OPERATIONS-34-W1' in d['claims']); print('rows:', len(d['claims']))"

echo "=== PICK 5bb32ee ==="
git cherry-pick 5bb32ee 2>&1 | tail -5 || echo "CONFLICT_OR_FAIL"

echo "=== STATUS after 5bb32ee ==="
git status --short | head -20
