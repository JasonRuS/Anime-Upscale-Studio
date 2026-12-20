"""Cold download audit. Never executes downloaded files. Run from app with Python 3.11+."""
import concurrent.futures
import argparse
import hashlib
import json
import re
import subprocess
import tempfile
from pathlib import Path
from urllib.parse import unquote

root = Path(__file__).resolve().parents[1]
resources = root / 'src-tauri/resources'
targets = {}


def register(name, url, digest, size=0):
    assert re.fullmatch('[a-fA-F0-9]{64}', digest) and url.startswith('https://')
    if url in targets:
        assert targets[url]['expected'] == digest.lower()
        return
    targets[url] = dict(name=name, url=url, expected=digest.lower(), size=size)


source = (root / 'src-tauri/src/components.rs').read_text('utf-8')
for block in re.findall(r'(?:asset|name): "[^"]+",\s*url: "https://[^}]+', source):
    name, url, digest = re.findall(r'"([^"]+)"', block)[:3]
    register(name, url, digest, int(re.search(r'\bbytes: ([\d_]+)', block)[1]))
assert len(targets) == source.count('url: "https://')
for pack in json.loads((resources / 'packs-windows-x64.json').read_text('utf-8-sig'))['packs']:
    register(pack['asset'], pack['url'], pack['sha256'], pack['bytes'])
for line in (resources / 'vsdrba-requirements.txt').read_text('utf-8').splitlines():
    if line.strip() and not line.startswith('#'):
        url, digest = line.split(' @ ')[1].split(' --hash=sha256:')
        register(unquote(url.split('/')[-1]), url, digest)
for item in json.loads((root / 'tools/portable-inputs.json').read_text('utf-8-sig')):
    register(item['asset'], item['url'], item['sha256'])


def download(row):
    with tempfile.TemporaryDirectory(dir=folder) as temp:
        file = Path(temp) / 'asset'
        row.update(ok=False, attempts=[])
        for attempt in range(4):
            start = file.stat().st_size if file.exists() else 0
            proc = subprocess.run(['curl.exe', '-q', '--proto', '=https', '-fLsS',
                                   '--continue-at', '-', '--connect-timeout', '20',
                                   '--speed-limit', '1024', '--speed-time', '90',
                                   '-o', str(file), '-w', '%{http_code}', row['url']],
                                  capture_output=True, text=True, errors='replace')
            row.update(http=proc.stdout, error=proc.stderr[-300:])
            row['attempts'].append(dict(offset=start, http=proc.stdout, code=proc.returncode))
            if proc.returncode == 0:
                with file.open('rb') as data:
                    row.update(received=file.stat().st_size, sha256=hashlib.file_digest(data, 'sha256').hexdigest())
                row['ok'] = row['sha256'] == row['expected'] and row['size'] in (0, row['received'])
                if row['ok']:
                    break
                file.unlink()
            elif proc.returncode == 33 or proc.stdout == '416':
                file.unlink(missing_ok=True)
        return row


folder = root / 'qa' / 'download-audit'
folder.mkdir(parents=True, exist_ok=True)
parser = argparse.ArgumentParser()
parser.add_argument('--retry-failed', action='store_true')
args = parser.parse_args()
output = folder / 'results.jsonl'
if args.retry_failed:
    failed = {r['url'] for r in map(json.loads, output.read_text('utf-8').splitlines()) if not r['ok']}
    targets = {url:r for url,r in targets.items() if url in failed}
    output = folder / 'retries.jsonl'
print(len(targets), 'unique URLs', flush=True)
with concurrent.futures.ThreadPoolExecutor(5) as pool, output.open('a' if args.retry_failed else 'w', encoding='utf-8') as report:
    jobs = [pool.submit(download, row) for row in sorted(targets.values(), key=lambda r: -r['size'])]
    for job in concurrent.futures.as_completed(jobs):
        row = job.result()
        print(json.dumps(row), file=report, flush=True)
        print('OK' if row['ok'] else 'FAIL', row['name'], row['http'], row.get('received'), flush=True)
raise SystemExit(int(any(not row['ok'] for row in targets.values())))
