"""以 Qwen3.8 的通過軌跡對 Gemma 4 E4B 做 LoRA 蒸餾（Borg M0 試做）。

資料：borg-eval --export-traces 匯出的 JSONL，每行 {"messages": [system, user, assistant]}。
只對 assistant 的回覆計算 loss。輸出：adapter（out/adapter）與合併後的模型（out/merged）。
"""
import json, random, sys, time, glob, os
import torch
from transformers import AutoTokenizer, AutoModelForImageTextToText
from peft import LoraConfig, get_peft_model

BASE = "models/gemma-4-E4B-it"
OUT = sys.argv[1] if len(sys.argv) > 1 else "out"
FILES = sorted(glob.glob("data/traces-*.jsonl"))
MAX_LEN, EPOCHS, LR, ACCUM = 4096, 2, 1e-4, 8
random.seed(0)
torch.manual_seed(0)

tok = AutoTokenizer.from_pretrained(BASE)  # Info: (20261219 - Luphia) 只訓練文字：不需要影像處理器（torchvision）

def chat(msgs, gen):
    kw = dict(tokenize=True, add_generation_prompt=gen, return_dict=False)
    try:
        ids = tok.apply_chat_template(msgs, enable_thinking=False, **kw)
    except TypeError:
        ids = tok.apply_chat_template(msgs, **kw)
    if isinstance(ids, dict):
        ids = ids["input_ids"]
    return list(ids)

rows, seen = [], set()
for f in FILES:
    for line in open(f, encoding="utf-8"):
        m = json.loads(line)["messages"]
        key = json.dumps(m, ensure_ascii=False)
        if key in seen:
            continue
        seen.add(key)
        prompt = chat(m[:-1], True)
        full = chat(m, False)
        if full[: len(prompt)] != prompt:
            raise SystemExit(f"chat template: prompt is not a prefix of the full conversation ({f})")
        if len(full) > MAX_LEN:
            continue
        labels = [-100] * len(prompt) + full[len(prompt):]
        rows.append((full, labels))
random.shuffle(rows)
SMOKE = os.environ.get("SMOKE") == "1"
if SMOKE:  # Info: (20261219 - Luphia) 煙霧測試：16 個例子、1 輪、不存檔
    rows, EPOCHS, ACCUM = rows[:16], 1, 8
print(f"{len(rows)} examples from {len(FILES)} files; avg {sum(len(r[0]) for r in rows)/max(1,len(rows)):.0f} tokens", flush=True)
print("sample target:", tok.decode([t for t in rows[0][1] if t != -100])[:300], flush=True)

model = AutoModelForImageTextToText.from_pretrained(BASE, dtype=torch.bfloat16, device_map={"": 0})
model.gradient_checkpointing_enable()
model.enable_input_require_grads()
cfg = LoraConfig(
    r=16, lora_alpha=32, lora_dropout=0.05, bias="none",
    # Info: (20261219 - Luphia) 只改語言模型的投影層（視覺與音訊編碼器不動）
    target_modules=r".*language_model.*\.(q_proj|k_proj|v_proj|o_proj|gate_proj|up_proj|down_proj)",
)
model = get_peft_model(model, cfg)
model.print_trainable_parameters()
opt = torch.optim.AdamW([p for p in model.parameters() if p.requires_grad], lr=LR, weight_decay=0.0)
total = EPOCHS * len(rows) // ACCUM
sched = torch.optim.lr_scheduler.LambdaLR(opt, lambda s: min(1.0, (s + 1) / 20) * max(0.0, 1 - s / max(1, total)))
model.train()
step, t0 = 0, time.time()
for ep in range(EPOCHS):
    random.shuffle(rows)
    run = 0.0
    for i, (ids, labels) in enumerate(rows):
        x = torch.tensor([ids], device="cuda")
        y = torch.tensor([labels], device="cuda")
        loss = model(input_ids=x, labels=y).loss / ACCUM
        loss.backward()
        run += loss.item()
        if (i + 1) % ACCUM == 0:
            torch.nn.utils.clip_grad_norm_(model.parameters(), 1.0)
            opt.step(); sched.step(); opt.zero_grad()
            step += 1
            if step % 10 == 0 or SMOKE:
                print(f"epoch {ep} step {step}/{total} loss {run/10:.4f} {time.time()-t0:.0f}s", flush=True)
                run = 0.0
if SMOKE:
    print("SMOKE_OK", f"peak {torch.cuda.max_memory_allocated() / 2**30:.1f} GiB", flush=True)
    sys.exit(0)
os.makedirs(OUT, exist_ok=True)
model.save_pretrained(f"{OUT}/adapter")
merged = model.merge_and_unload()
merged.save_pretrained(f"{OUT}/merged")
tok.save_pretrained(f"{OUT}/merged")
# Info: (20261219 - Luphia) 模型設定也引用處理器的檔案：一併複製
import shutil
for n in ("processor_config.json", "chat_template.jinja", "generation_config.json"):
    if os.path.exists(f"{BASE}/{n}"):
        shutil.copy(f"{BASE}/{n}", f"{OUT}/merged/{n}")
print("TRAIN_DONE", time.time() - t0, flush=True)
