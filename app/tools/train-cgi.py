"""Train the embedded patch classifier with synthetic cel/Phong shading pairs."""
from pathlib import Path
import numpy as np
from PIL import Image, ImageFilter

rng = np.random.default_rng(440)
y, x = np.indices((48, 48))
def pair():
    bg = rng.uniform(30, 210) + x * rng.uniform(-0.7, 0.7)
    layers = [bg.copy(), bg.copy()]
    for _ in range(rng.integers(2, 8)):
        a, b = rng.uniform(-5, 53, 2)
        u, v = (x-a)/rng.uniform(7, 35), (y-b)/rng.uniform(6, 32)
        d = u*u + v*v
        z = np.sqrt(np.maximum(0, 1-d))
        l = rng.normal(size=3)
        l[2] = abs(l[2])
        l /= np.linalg.norm(l)
        lit = np.clip(u*l[0]+v*l[1]+z*l[2], 0, 1)
        base, gain = rng.uniform(10, 130), rng.uniform(45, 136)
        cel = np.round(lit*2)/2
        for image, shade in zip(layers, [cel, lit + .35*lit**18]):
            image[d<1] = (base + gain*shade)[d<1]
        if rng.random()<.75:
            layers[0][(d<1)&(d>.86)] = base*.35
    for layer in layers:
        frame = Image.fromarray(layer.clip(0,255).astype("uint8"))
        frame = frame.filter(ImageFilter.GaussianBlur(rng.uniform(0,1.3)))
        f = np.clip(np.asarray(frame).astype(float)+rng.normal(0,rng.uniform(0,2.4),x.shape),0,255).astype(int)
        g = np.diff(f,axis=1)
        diff = abs(g[:,1:])
        curve = abs(np.diff(g,axis=1))
        yield [np.mean(diff<=k) for k in (0,1,3,7,15,31)] + [np.mean(curve<=k) for k in (0,1,3,7,15)] + [np.mean(g[:,1:]*g[:,:-1]>0)]

X = np.array([row for _ in range(2400) for row in pair()])
Y = np.arange(len(X))[:,None]%2
mu, scale = X[:-800].mean(0), X[:-800].std(0)
X = (X-mu)/scale
W = rng.normal(0,.3,(12,20))
B = np.zeros(20)
V = rng.normal(0,.3,(20,1))
C = np.zeros(1)
def predict(x):
    h = np.tanh(x@W+B)
    return h, 1/(1+np.exp(-h@V-C))
for _ in range(5500):
    idx = rng.integers(0,4000,96)
    h,p = predict(X[idx])
    e = (p-Y[idx])*.045/len(idx)
    dh = (e@V.T)*(1-h*h)
    V -= h.T@e
    C -= e.sum(0)
    W -= X[idx].T@dh
    B -= dh.sum(0)
p = predict(X[-800:])[1]
print("Synthetic test accuracy",np.mean((p>.5)==Y[-800:]))
params = np.concatenate([a.flatten() for a in [mu, scale, W, B, V, C]])
import json
(Path(__file__).resolve().parents[1]/"src-tauri/src/cgi_weights.json").write_text(json.dumps(params.round(8).tolist()))
