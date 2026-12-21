//! Rewrites the one operator RTen lacks, DynamicQuantizeMatMul, with the standard
//! operators it stands for. Weights and everything else are copied unchanged.
use std::borrow::Cow;

const NOT_ONNX: &str = "Invalid ONNX file";
type Result<T> = std::result::Result<T, &'static str>;
type Chunks<'a> = Vec<Cow<'a, [u8]>>;

struct Field<'a> { number: u64, value: &'a [u8], raw: &'a [u8] }

fn varint(b: &[u8], at: &mut usize) -> Result<u64> {
    let mut v = 0;
    for shift in (0..64).step_by(7) {
        let x = *b.get(*at).ok_or(NOT_ONNX)?;
        *at += 1;
        v |= u64::from(x & 127) << shift;
        if x < 128 { return Ok(v); }
    }
    Err(NOT_ONNX)
}

/// The fields of one protobuf message. Only length-delimited fields have a value.
fn fields(b: &[u8]) -> Result<Vec<Field<'_>>> {
    let (mut out, mut at) = (Vec::new(), 0);
    while at < b.len() {
        let start = at;
        let key = varint(b, &mut at)?;
        let len = match key & 7 {
            0 => { varint(b, &mut at)?; 0 }
            1 => 8,
            2 => varint(b, &mut at)? as usize,
            5 => 4,
            _ => return Err(NOT_ONNX),
        };
        let end = at.checked_add(len).filter(|e| *e <= b.len()).ok_or(NOT_ONNX)?;
        let value = if key & 7 == 2 { &b[at..end] } else { &[] };
        at = end;
        out.push(Field { number: key >> 3, value, raw: &b[start..end] });
    }
    Ok(out)
}

fn put_varint(out: &mut Vec<u8>, mut v: u64) {
    while v > 127 { out.push(v as u8 | 128); v >>= 7; }
    out.push(v as u8);
}

fn put(out: &mut Vec<u8>, number: u64, value: &[u8]) {
    put_varint(out, number << 3 | 2);
    put_varint(out, value.len() as u64);
    out.extend_from_slice(value);
}

fn wrap<'a>(number: u64, inner: Chunks<'a>) -> Chunks<'a> {
    let mut head = Vec::new();
    put_varint(&mut head, number << 3 | 2);
    put_varint(&mut head, inner.iter().map(|c| c.len() as u64).sum());
    let mut out = vec![Cow::Owned(head)];
    out.extend(inner);
    out
}

// ModelProto: graph 7, metadata_props 14. GraphProto: node 1.
// NodeProto: input 1, output 2, name 3, op_type 4, attribute 5. AttributeProto: g 6.
fn new_node(op: &str, inputs: &[&str], output: &[&str], attribute: &[u8]) -> Vec<u8> {
    let mut n = Vec::new();
    for i in inputs { put(&mut n, 1, i.as_bytes()); }
    for o in output { put(&mut n, 2, o.as_bytes()); }
    put(&mut n, 3, format!("{}_{op}", output[0]).as_bytes());
    put(&mut n, 4, op.as_bytes());
    if !attribute.is_empty() { put(&mut n, 5, attribute); }
    let mut out = Vec::new();
    put(&mut out, 1, &n);
    out
}

fn node<'a>(f: &Field<'a>) -> Result<Chunks<'a>> {
    let parts = fields(f.value)?;
    let text = |n: u64| parts.iter().filter(|p| p.number == n).map(|p| std::str::from_utf8(p.value).map_err(|_| NOT_ONNX)).collect::<Result<Vec<_>>>();
    if text(4)?.first() == Some(&"DynamicQuantizeMatMul") {
        let (inputs, outputs) = (text(1)?, text(2)?);
        let (&[a, weights, scale, ref rest @ ..], &[out]) = (&inputs[..], &outputs[..]) else { return Err(NOT_ONNX) };
        let zero = rest.first().filter(|z| !z.is_empty());
        let bias = rest.get(1).filter(|b| !b.is_empty());
        let name = |s: &str| format!("{out}_{s}");
        let (qa, a_scale, a_zero, product, float, both, plain) = (name("a"), name("a_scale"), name("a_zero"), name("product"), name("float"), name("scale"), name("plain"));
        let mut to_float = Vec::new();
        put(&mut to_float, 1, b"to");
        to_float.extend([3 << 3, 1, 0xa0, 1, 2]); // i = FLOAT, type = INT
        let mut factors: Vec<&str> = vec![&qa, weights, &a_zero];
        factors.extend(zero);
        let mut made = new_node("DynamicQuantizeLinear", &[a], &[&qa, &a_scale, &a_zero], &[]);
        made.extend(new_node("MatMulInteger", &factors, &[&product], &[]));
        made.extend(new_node("Cast", &[&product], &[&float], &to_float));
        made.extend(new_node("Mul", &[&a_scale, scale], &[&both], &[]));
        made.extend(new_node("Mul", &[&float, &both], &[if bias.is_some() { &plain } else { out }], &[]));
        if let Some(bias) = bias { made.extend(new_node("Add", &[&plain, bias], &[out], &[])); }
        return Ok(vec![Cow::Owned(made)]);
    }
    // Loops and branches keep their graphs in attributes.
    let mut inner = Vec::new();
    for p in &parts {
        if p.number != 5 { inner.push(Cow::Borrowed(p.raw)); continue; }
        let mut attribute = Vec::new();
        for q in fields(p.value)? {
            if q.number == 6 { attribute.extend(wrap(6, graph(q.value)?)); } else { attribute.push(Cow::Borrowed(q.raw)); }
        }
        inner.extend(wrap(5, attribute));
    }
    Ok(wrap(1, inner))
}

fn graph(b: &[u8]) -> Result<Chunks<'_>> {
    let mut out = Vec::new();
    for f in fields(b)? {
        if f.number == 1 { out.extend(node(&f)?); } else { out.push(Cow::Borrowed(f.raw)); }
    }
    Ok(out)
}

/// The model as pieces to write in order, so the weights are never copied in memory.
pub fn for_rten(model: &[u8]) -> Result<Chunks<'_>> {
    let mut out = Vec::new();
    for f in fields(model)? {
        if f.number == 7 { out.extend(wrap(7, graph(f.value)?)); } else { out.push(Cow::Borrowed(f.raw)); }
    }
    Ok(out)
}

pub fn metadata<'a>(model: &'a [u8], key: &str) -> Option<&'a str> {
    fields(model).ok()?.iter().filter(|f| f.number == 14).find_map(|f| {
        let entry = fields(f.value).ok()?;
        let value = |n| entry.iter().find(|e| e.number == n).and_then(|e| std::str::from_utf8(e.value).ok());
        if value(1) == Some(key) { value(2) } else { None }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(parts: &[(u64, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        for (n, v) in parts { put(&mut out, *n, v); }
        out
    }
    fn ops(graph: &[u8]) -> Vec<String> {
        fields(graph).unwrap().iter().filter(|f| f.number == 1).map(|f| {
            String::from_utf8(fields(f.value).unwrap().iter().find(|p| p.number == 4).unwrap().value.to_vec()).unwrap()
        }).collect()
    }

    #[test]
    fn quantized_products_become_standard_operators() {
        let product = |bias: &[u8]| message(&[(1, b"x"), (1, b"w"), (1, b"s"), (1, b""), (1, bias), (2, b"y"), (4, b"DynamicQuantizeMatMul"), (7, b"com.microsoft")]);
        // One product at the top level and one with a bias inside a loop body.
        let body = message(&[(1, &product(b"b"))]);
        let looped = message(&[(2, b"z"), (4, b"Loop"), (5, &message(&[(1, b"body"), (6, &body)]))]);
        let weights = vec![7u8; 300];
        let graph = message(&[(1, &product(b"")), (1, &looped), (5, &weights)]);
        let model = message(&[(7, &graph), (14, &message(&[(1, b"tokenizer"), (2, b"words")]))]);

        let made = for_rten(&model).unwrap().concat();
        let top = fields(&made).unwrap();
        let graph = top[0].value;
        assert_eq!(ops(graph), ["DynamicQuantizeLinear", "MatMulInteger", "Cast", "Mul", "Mul", "Loop"]);
        let parts = fields(graph).unwrap();
        assert_eq!(parts.last().unwrap().value, weights);
        let looped = fields(parts[5].value).unwrap();
        let attribute = fields(looped.iter().find(|p| p.number == 5).unwrap().value).unwrap();
        assert_eq!(ops(attribute[1].value), ["DynamicQuantizeLinear", "MatMulInteger", "Cast", "Mul", "Mul", "Add"]);
        assert_eq!(metadata(&made, "tokenizer"), Some("words"));
        assert!(for_rten(&model[..model.len() - 1]).is_err());
    }
}
