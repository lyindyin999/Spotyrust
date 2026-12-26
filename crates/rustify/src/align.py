"""Spotyrust Lyrics Engine 3.2. Audio enters through stdin, only timestamps leave."""
import io, json, os, re, sys, unicodedata

def normalized(text, roman):
    s = roman.romanize_string(text.lower())
    return re.sub("[^a-z]", "", unicodedata.normalize("NFKD", s).lower())

def words(text, roman):
    out = []
    for m in re.finditer(r"\S+", text):
        word = normalized(m.group(), roman)
        if word:
            out.append((len(text[:m.start()].encode()), word))
    return out

def boundaries(items, spans, begin, step, left, right):
    if not items or len(items) != len(spans) or any(not row for row in spans):
        return []
    scores = [sum(x.score for x in row) / len(row) for row in spans]
    if min(scores) < .09 or sum(scores) / len(scores) < .42:
        return []
    result = []
    for i, ((byte, _), tokens) in enumerate(zip(items, spans)):
        start = max(left, round(begin + step * tokens[0].start))
        end = min(right, round(begin + step * tokens[-1].end))
        if i + 1 < len(spans):
            end = min(end, round(begin + step * spans[i+1][0].start))
        if end <= start or (result and start < result[-1][2]):
            return []
        result.append([byte, start, end])
    return result

def separate(audio, rate, net, sr, torch, ta):
    # Overlap-add prevents seams at the six second window boundaries.
    x = ta.functional.resample(audio, rate, sr) if rate != sr else audio
    if x.size(0) == 1:
        x = x.expand(2, -1).contiguous()
    out = torch.zeros(x.size(1))
    weight = torch.zeros_like(out)
    hop, overlap = 5 * sr, sr
    for start in range(0, x.size(1), hop):
        part = x[:2, start:start+hop+overlap]
        length = part.size(1)
        if not length:
            break
        ref = part.mean(0)
        scale = ref.std(unbiased=False).clamp_min(1e-5)
        z = torch.nn.functional.pad((part-ref.mean()) / scale, (0, hop+overlap-length))
        voice = net(z.unsqueeze(0))[0, net.sources.index("vocals"), :, :length].mean(0) * scale
        w = torch.ones(length)
        n = min(overlap, length)
        if start:
            w[:n] *= torch.linspace(0, 1, n)
        if start + length < x.size(1):
            w[-n:] *= torch.linspace(1, 0, n)
        out[start:start+length] += w * voice
        weight[start:start+length] += w
        if start + length >= x.size(1):
            break
    return ta.functional.resample(out / weight.clamp_min(1e-5), sr, 16000)

def run():
    import torch, torchaudio as ta, soundfile as sf, uroman
    torch.set_num_threads(2)
    torch.set_num_interop_threads(1)
    sep, fa = ta.pipelines.HDEMUCS_HIGH_MUSDB_PLUS, ta.pipelines.MMS_FA
    if "--setup" in sys.argv:
        with torch.inference_mode():
            net = sep.get_model().eval()
            test = torch.zeros(2, 44100)
            test[:, ::75] = .08
            probe = separate(test, 44100, net, sep.sample_rate, torch, ta)
            emission, _ = fa.get_model().eval()(probe[None])
            token = fa.get_tokenizer()(["test"])
            assert len(fa.get_aligner()(emission[0], token)) == 1
            assert words("тест", uroman.Uroman())
        return
    # Inference must never redownload models or issue network requests.
    def offline(*args, **kwargs):
        raise RuntimeError("Run Install Lyrics 3.2.command again")
    torch.hub.download_url_to_file = offline
    os.nice(10)
    spec = json.loads(sys.stdin.buffer.readline(2**20))
    source = io.BytesIO(sys.stdin.buffer.read(96*1024*1024))
    roman = uroman.Uroman()
    result = []
    with torch.inference_mode(), sf.SoundFile(source) as f:
        rate = f.samplerate
        if f.channels not in (1, 2) or not 8000 <= rate <= 192000:
            return
        if abs(len(f)*1000/rate - spec["duration"]) > 1200:
            return
        net = sep.get_model().eval()
        model = fa.get_model().eval()
        tokenize, align = fa.get_tokenizer(), fa.get_aligner()
        for index, start, end, text in spec["lines"]:
            items = words(text, roman)
            if not items or not 350 <= end-start <= 16000:
                continue
            begin = max(0, start - 250)
            f.seek(int(rate * begin / 1000))
            samples = f.read(int(rate * (end + 250 - begin)/1000), dtype="float32", always_2d=True)
            if len(samples) < rate // 3:
                continue
            voice = separate(torch.from_numpy(samples.T.copy()), rate, net, sep.sample_rate, torch, ta)
            if voice.abs().max().item() < .0005:
                continue
            emission, _ = model(voice[None])
            if not emission.size(1):
                continue
            try:
                spans = align(emission[0], tokenize([word for _, word in items]))
            except (RuntimeError, ValueError, KeyError):
                continue
            marks = boundaries(items, spans, begin, len(voice)/16/emission.size(1), start, end)
            if marks:
                result.append([index, marks])
    print(json.dumps(result, separators=(",", ":")))

if __name__ == "__main__":
    run()
