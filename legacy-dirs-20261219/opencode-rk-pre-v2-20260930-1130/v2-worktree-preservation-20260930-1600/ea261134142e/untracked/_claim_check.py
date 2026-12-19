import json, pathlib
doc = json.loads(pathlib.Path('tasks/completion/claims.json').read_text())
row = doc['claims'].get('TUI-011', {})
print(json.dumps(row, indent=2))
