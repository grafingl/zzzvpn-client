"""Measure complete, unscaled WGPU frames. No reference data is compiled into the GUI."""
from pathlib import Path
import argparse
import json
import shutil
import subprocess
from PIL import Image
import numpy as np
from capture import HERE,OUT


def compare(reference,folder):
    current=OUT/'reference/reference.png'
    folder.mkdir(exist_ok=True,parents=True)
    reference=reference.resolve()
    shutil.copyfile(reference,folder/'reference.png')
    shutil.copyfile(current,folder/'client.png')
    images=[]
    for f in (reference,current):
        with Image.open(f) as im:
            assert im.size==(872,1802), (f,im.size)
            images.append(np.asarray(im.convert('RGB'),dtype=np.int16))
    diff=np.abs(images[0]-images[1])
    metrics={'resolution':[872,1802],'mean_absolute_error':round(float(diff.mean()),4),'regions':{}}
    # The chosen 80% dial reflows the controls underneath. Locate the new
    # search bands via the status centre, keeping both images in native pixels.
    targets=(current.parent/'reference.targets').read_text(encoding="utf-8").splitlines()
    status_y=next(float(line.split()[1]) for line in targets if line.endswith('Сведения о подключении'))
    shift=round(status_y*2-856)
    # Bounding boxes use inclusive coordinates. We measure the ink, not the hit boxes.
    for title,box in [
        ('Логотип',(15,9,301,100)),('Системные кнопки',(600,10,868,100)),
        ('Белые дуги',(130,218,732,803)),('Знак питания',(315,395,560,655)),
        ('Статус',(125,802,639,933)),('Переключатель',(15,921,855,1089)),
        ('Заголовок страны',(196,1111,717,1187)),('Название узла',(197,1188,692,1243)),
        ('Главная',(8,1631,209,1729)),('Серверы',(230,1631,414,1729)),
        ('Избранное',(420,1631,635,1729)),('Настройки',(653,1631,851,1729)),
        ('Подписи вкладок',(15,1730,857,1797))]:
        def bbox(image,region):
            x,y,u,v=region
            yy,xx=np.where(image[y:v,x:u].max(axis=2)>105)
            return [int(xx.min()+x),int(yy.min()+y),int(xx.max()+x),int(yy.max()+y)]
        x,y,u,v=box
        if title in ('Статус','Переключатель','Заголовок страны','Название узла'):
            adjusted=(x,y+shift,u,v+shift)
        elif title=='Белые дуги':
            adjusted=(x,y,u,v+min(shift,0))
        else:
            adjusted=box
        one,two=bbox(images[0],box),bbox(images[1],adjusted)
        metrics['regions'][title]={'reference':one,'client':two,
                                    'difference':[b-a for a,b in zip(one,two)]}
    (folder/'metrics.json').write_text(json.dumps(metrics,ensure_ascii=False,indent=2)+'\n',encoding='utf-8')
    subprocess.run(['pwsh','-NoProfile','-File',str(HERE/'compare_reference.ps1'),
                    '-Reference',str(reference),'-Capture',str(current),'-Out',str(folder.resolve())],check=True)
    with Image.open(folder/'side-by-side.png') as pair:
        assert pair.size==(1744,1802)
        pixels=np.asarray(pair.convert("RGB"))
        assert np.array_equal(pixels[:,:872],images[0]) and np.array_equal(pixels[:,872:],images[1])
    with Image.open(folder/'overlay-50.png') as overlay:
        assert overlay.size==(872,1802)
        blended=np.asarray(overlay.convert("RGB"),dtype=np.int16)
        assert np.max(abs(2*blended-images[0]-images[1]))<=5
    def coordinates(coords):
        return ', '.join(map(str,coords))
    rows='\n'.join(f'<tr><th>{name}</th><td>{coordinates(m["reference"])}</td><td>{coordinates(m["client"])}</td></tr>'
        for name,m in metrics['regions'].items())
    template=(HERE/'compare.html').read_text(encoding="utf-8")
    (folder/'index.html').write_text(template.replace('{areas}',rows).replace('{error}',str(metrics['mean_absolute_error']).replace('.',',')),encoding='utf-8')
    print('Compared at native resolution. Mean absolute RGB difference',metrics['mean_absolute_error'])
    return metrics


if __name__=='__main__':
    parser=argparse.ArgumentParser()
    parser.add_argument('reference',type=Path)
    parser.add_argument('folder',type=Path)
    args=parser.parse_args()
    compare(args.reference,args.folder)
