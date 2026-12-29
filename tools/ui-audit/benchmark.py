"""Measure a 500-node directory, scrolling and the minimized render count."""
import argparse
import csv
import json
from statistics import median, quantiles
from capture import HERE, OUT, build, capture


def summary(folder):
    with (folder/'frames.csv').open(encoding='ascii') as source:
        rows = list(csv.DictReader(source))
    if len(rows) != 240:
        raise RuntimeError(f'Expected 240 frames, found {len(rows)}')
    # Exclude first frame after the command (idle interval) and shader warmup.
    samples=rows[10:]
    result={'nodes':500, 'frames':len(samples), 'excluded_warmup':10}
    for key in ('render_us','interval_us'):
        series=[int(row[key])/1000 for row in samples]
        result[key.removesuffix('_us')+'_ms']={
            'p50':round(median(series),3),
            'p95':round(quantiles(series,n=100,method='inclusive')[94],3),
            'max':round(max(series),3)}
    line=next(l for l in (folder/'check.log').read_text(encoding='utf-8').splitlines() if l.startswith('minimized ms='))
    result['minimized']={k:int(v) for k,v in (part.split('=') for part in line.split()[1:])}
    assert result['minimized']['frames']==0
    data=json.dumps(result,indent=2)
    (folder/'measurement.json').write_text(data+'\n',encoding='utf-8')
    print(data)


if __name__ == '__main__':
    parser=argparse.ArgumentParser()
    parser.add_argument('--read',action='store_true',help='Summarize the just-completed run.')
    args=parser.parse_args()
    if not args.read:
        capture(build(release=True), HERE/'cases/stress.txt')
    summary(OUT/'stress')
