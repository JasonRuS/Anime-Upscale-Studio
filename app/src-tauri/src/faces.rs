//! Inference for the bundled 24×24 anime LBP cascade. See animeface.xml for its MIT notice.
use std::sync::LazyLock;
struct Node {
    rect: [usize; 4],
    bits: [i32; 8],
    leaves: [f32; 2],
}
struct Stage {
    limit: f32,
    nodes: Vec<Node>,
}
fn tags<'a>(s: &'a str, tag: &str) -> Vec<&'a str> {
    s.split(&format!("<{tag}>"))
        .skip(1)
        .map(|p| p.split('<').next().unwrap().trim())
        .collect()
}
fn numbers<T: std::str::FromStr, const N: usize>(s: &str) -> [T; N] {
    let mut it = s.split_ascii_whitespace();
    std::array::from_fn(|_| it.next().unwrap().parse().ok().unwrap())
}
// Only parse the fixed, build-time resource.
static MODEL: LazyLock<Vec<Stage>> = LazyLock::new(|| {
    let xml = include_str!("animeface.xml");
    let rects: Vec<[usize; 4]> = tags(xml, "rect").into_iter().map(numbers).collect();
    xml.split("<stageThreshold>")
        .skip(1)
        .map(|stage| {
            let limit = stage.split('<').next().unwrap().trim().parse().unwrap();
            let nodes = tags(stage, "internalNodes")
                .into_iter()
                .zip(tags(stage, "leafValues"))
                .map(|(n, v)| {
                    let a: [i32; 11] = numbers(n);
                    Node {
                        rect: rects[a[2] as usize],
                        bits: a[3..].try_into().unwrap(),
                        leaves: numbers(v),
                    }
                })
                .collect();
            Stage { limit, nodes }
        })
        .collect()
});
fn accepts(sum: &[i32], offset: usize, stride: usize) -> bool {
    for stage in MODEL.iter() {
        let mut score = 0.;
        for node in &stage.nodes {
            let [x, y, w, h] = node.rect;
            let base = offset + x + y * stride;
            let cell = |i: usize, j: usize| {
                let k = base + i * w + j * h * stride;
                sum[k] + sum[k + w + h * stride] - sum[k + w] - sum[k + h * stride]
            };
            let c = cell(1, 1);
            let mut code = 0usize;
            for (i, j) in [
                (0, 0),
                (1, 0),
                (2, 0),
                (2, 1),
                (2, 2),
                (1, 2),
                (0, 2),
                (0, 1),
            ] {
                code = (code << 1) | usize::from(cell(i, j) >= c);
            }
            score += node.leaves[usize::from(node.bits[code / 32] & (1i32 << (code % 32)) == 0)];
        }
        if score < stage.limit - 0.00001 {
            return false;
        }
    }
    true
}
pub fn detect(frame: &[u8], w: usize, h: usize) -> Vec<[usize; 4]> {
    let mut votes: Vec<(usize, usize, usize, usize)> = Vec::new();
    let mut size = 24;
    while size <= w.min(h) {
        let (dw, dh) = (w * 24 / size, h * 24 / size);
        let stride = dw + 1;
        let mut sum = vec![0i32; stride * (dh + 1)];
        for y in 0..dh {
            let mut row = 0;
            for x in 0..dw {
                row += frame[(y * h / dh) * w + x * w / dw] as i32;
                sum[(y + 1) * stride + x + 1] = sum[y * stride + x + 1] + row;
            }
        }
        for y in (0..=dh - 24).step_by(2) {
            for x in (0..=dw - 24).step_by(2) {
                if !accepts(&sum, y * stride + x, stride) {
                    continue;
                }
                let (cx, cy) = ((x + 12) * size / 24, (y + 12) * size / 24);
                if let Some((a, b, d, n)) = votes.iter_mut().find(|v| {
                    v.0.abs_diff(cx) < size / 4
                        && v.1.abs_diff(cy) < size / 4
                        && v.2.abs_diff(size) < size / 2
                }) {
                    *a = (*a * *n + cx) / (*n + 1);
                    *b = (*b * *n + cy) / (*n + 1);
                    *d = (*d * *n + size) / (*n + 1);
                    *n += 1;
                } else {
                    votes.push((cx, cy, size, 1))
                }
            }
        }
        size += size / 9;
    }
    votes.sort_by_key(|v| std::cmp::Reverse(v.3));
    let mut boxes = Vec::<[usize;4]>::new();
    for (cx,cy,d,count) in votes {
        if count < 3 { break; }
        let x=cx.saturating_sub(d/2).min(w-d);
        let y=cy.saturating_sub(d/2).min(h-d);
        if boxes.iter().any(|&[a,b,s,_]| {
            let overlap=(x+d).min(a+s).saturating_sub(x.max(a)) *
                (y+d).min(b+s).saturating_sub(y.max(b));
            overlap*3 > d*d+s*s
        }) {continue;}
        boxes.push([x,y,d,d]);
    }
    boxes
}
#[test]
fn model_shape() {
    assert_eq!(MODEL.len(), 20);
    for n in MODEL.iter().flat_map(|s| &s.nodes) {
        let [x, y, w, h] = n.rect;
        assert!(x + 3 * w <= 24 && y + 3 * h <= 24)
    }
    assert!(detect(&[64; 96 * 64], 96, 64).is_empty());
}
