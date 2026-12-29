"""Synthetic Llama for an isolated provider smoke test. No training data or downloads."""
from math import prod
from struct import pack


def _text(value):
    raw = value.encode("utf-8")
    return pack("<Q", len(raw)) + raw


def gguf(letter="A"):
    """Return a GGUF v3 whose response to 'hello' is the chosen letter then EOS.

    The letter and its structured answer have embedding -e0. Other tokens
    have embedding +e0. The residual path preserves the sign, so generating
    either answer selects EOS on the next step.
    """
    if letter not in ("A", "B"):
        raise ValueError("Expected synthetic answer A or B")
    width, heads, layers, hidden = 128, 2, 2, 384
    # SentencePiece vocabulary with all byte fallbacks, a space marker,
    # printable ASCII and a few ordinary merged pieces.
    tokens = ["<unk>", "<s>", "</s>"]
    tokens.extend(f"<0x{i:02X}>" for i in range(256))
    tokens.append("▁")
    tokens.extend(chr(i) for i in range(33, 127))
    tokens.extend("▁" + c for c in "abcdefghijklmnopqrstuvwxyzABCD")
    # Unconstrained chat chooses the letter. A JSON grammar masks that token, leaving
    # the complete structured reply as the second-highest scoring token.
    structured = len(tokens) - 1
    tokens[structured] = '{"answer":"' + letter + '"}'
    vocab = len(tokens)
    kinds = [2, 3, 3] + [6] * 256 + [1] * (vocab - 259)
    scores = [-100.0] * 259 + [-1.0] * (vocab - 259)
    answer, eos = tokens.index(letter), tokens.index("</s>")
    template = (
        "{% for message in messages %}"
        "{{ message['role'] + ': ' + message['content'] + '\\n' }}"
        "{% endfor %}{% if add_generation_prompt %}assistant:{% endif %}"
    )

    meta = []

    def field(key, kind, data):
        meta.append(_text(key) + pack("<I", kind) + data)

    def array(key, kind, items, encode):
        field(key, 9, pack("<IQ", kind, len(items)) + b"".join(map(encode, items)))

    for key, value in {
        "general.architecture": "llama",
        "general.type": "model",
        "general.name": "Synthetic Llama smoke fixture",
        "tokenizer.ggml.model": "llama",
        "tokenizer.chat_template": template,
    }.items():
        field(key, 8, _text(value))
    for key, value in {
        "general.file_type": 0,
        "general.alignment": 32,
        "llama.context_length": 4096,
        "llama.embedding_length": width,
        "llama.feed_forward_length": hidden,
        "llama.block_count": layers,
        "llama.attention.head_count": heads,
        "llama.attention.head_count_kv": heads,
        "llama.rope.dimension_count": width // heads,
        "llama.vocab_size": vocab,
        "tokenizer.ggml.unknown_token_id": 0,
        "tokenizer.ggml.bos_token_id": 1,
        "tokenizer.ggml.eos_token_id": eos,
    }.items():
        field(key, 4, pack("<I", value))
    field("llama.attention.layer_norm_rms_epsilon", 6, pack("<f", 1e-5))
    field("llama.rope.freq_base", 6, pack("<f", 10000.0))
    field("tokenizer.ggml.add_bos_token", 7, pack("<?", True))
    field("tokenizer.ggml.add_eos_token", 7, pack("<?", False))
    array("tokenizer.ggml.tokens", 8, tokens, _text)
    array("tokenizer.ggml.scores", 6, scores, lambda x: pack("<f", x))
    array("tokenizer.ggml.token_type", 5, kinds, lambda x: pack("<i", x))

    table = []
    body = bytearray()

    def tensor(name, shape, data=None):
        # Dimensions are ordered from contiguous to outermost in GGUF.
        table.append(_text(name + ".weight") + pack("<I", len(shape))
                     + pack(f"<{len(shape)}Q", *shape) + pack("<IQ", 0, len(body)))
        size = 4 * prod(shape)
        assert data is None or len(data) == size
        body.extend(bytes(size) if data is None else data)
        body.extend(bytes(-len(body) % 32))

    def row(first):
        return pack("<f", first) + bytes(4 * (width - 1))

    norm = pack("<f", 1) * width
    tensor("token_embd", (width, vocab),
           b"".join(row(-1 if i in (answer, structured) else 1) for i in range(vocab)))
    for i in range(layers):
        prefix = f"blk.{i}."
        tensor(prefix + "attn_norm", (width,), norm)
        for name in ("attn_q", "attn_k", "attn_v", "attn_output"):
            tensor(prefix + name, (width, width))
        tensor(prefix + "ffn_norm", (width,), norm)
        tensor(prefix + "ffn_gate", (width, hidden))
        tensor(prefix + "ffn_up", (width, hidden))
        tensor(prefix + "ffn_down", (hidden, width))
    tensor("output_norm", (width,), norm)
    logits = {answer: 16, structured: 8, eos: -16}
    tensor("output", (width, vocab), b"".join(row(logits.get(i, 0)) for i in range(vocab)))
    header = pack("<4sIQQ", b"GGUF", 3, len(table), len(meta)) + b"".join(meta + table)
    return header + bytes(-len(header) % 32) + body
