"""產生 `eval/tasks-look-holdout`：檢驗「座標軸單位」準則的保留題（2026-11-02）。

調整 LOOK_INSTRUCTIONS 時只看過 `look-no-units` 一題，這組圖表的樣式、題材、單位位置都不同，
用來確認改提示後真的抓得到缺單位、而單位寫在別處（標題、刻度、軸標題）時不誤報。
用法：python3 make_holdout.py（需要 Playwright 與中文字型）。
"""
import base64, pathlib, textwrap
from playwright.sync_api import sync_playwright

OUT = pathlib.Path(__file__).resolve().parents[2] / "eval" / "tasks-look-holdout"
W, H = 800, 520
FONT = "font-family:'Noto Sans CJK TC','Noto Sans TC',sans-serif"


def frame(title, body, sub=""):
    return f"""<html><body style="margin:0;background:#fff;{FONT}">
<div style="padding:24px 32px"><div style="font-size:24px;font-weight:700;color:#222">{title}</div>
<div style="font-size:14px;color:#666;margin-top:4px">{sub}</div>
<svg width="736" height="400" style="margin-top:12px" font-size="14" fill="#333">{body}</svg></div></body></html>"""


def axes(y_ticks, y_fmt, x_labels, y_title="", x_title="", ox=80, oy=340, w=620, h=300):
    s = f'<line x1="{ox}" y1="{oy}" x2="{ox + w}" y2="{oy}" stroke="#444"/><line x1="{ox}" y1="{oy}" x2="{ox}" y2="{oy - h}" stroke="#444"/>'
    lo, hi = y_ticks[0], y_ticks[-1]
    for t in y_ticks:
        y = oy - (t - lo) / (hi - lo) * h
        s += f'<line x1="{ox}" y1="{y}" x2="{ox + w}" y2="{y}" stroke="#eee"/><text x="{ox - 10}" y="{y + 5}" text-anchor="end">{y_fmt(t)}</text>'
    step = w / len(x_labels)
    for i, l in enumerate(x_labels):
        s += f'<text x="{ox + step * (i + .5)}" y="{oy + 22}" text-anchor="middle">{l}</text>'
    if y_title:
        s += f'<text transform="translate(22,{oy - h / 2}) rotate(-90)" text-anchor="middle">{y_title}</text>'
    if x_title:
        s += f'<text x="{ox + w / 2}" y="{oy + 50}" text-anchor="middle">{x_title}</text>'
    return s, (lambda v: oy - (v - lo) / (hi - lo) * h), (lambda i: ox + step * (i + .5)), step


def line(vals, ticks, fmt, labels, **kw):
    s, fy, fx, _ = axes(ticks, fmt, labels, **kw)
    pts = " ".join(f"{fx(i)},{fy(v)}" for i, v in enumerate(vals))
    s += f'<polyline points="{pts}" fill="none" stroke="#2f6fb0" stroke-width="3"/>'
    s += "".join(f'<circle cx="{fx(i)}" cy="{fy(v)}" r="4" fill="#2f6fb0"/>' for i, v in enumerate(vals))
    return s


def bars(vals, ticks, fmt, labels, **kw):
    s, fy, fx, step = axes(ticks, fmt, labels, **kw)
    for i, v in enumerate(vals):
        s += f'<rect x="{fx(i) - step * .3}" y="{fy(v)}" width="{step * .6}" height="{fy(ticks[0]) - fy(v)}" fill="#e0893a"/>'
    return s


def hbars(rows, maxv, fmt_tick, ticks):
    ox, oy, w = 140, 30, 560
    s = ""
    for t in ticks:
        x = ox + t / maxv * w
        s += f'<line x1="{x}" y1="{oy - 10}" x2="{x}" y2="{oy + 44 * len(rows)}" stroke="#eee"/><text x="{x}" y="{oy + 44 * len(rows) + 20}" text-anchor="middle">{fmt_tick(t)}</text>'
    for i, (name, v) in enumerate(rows):
        y = oy + 44 * i
        s += f'<text x="{ox - 10}" y="{y + 22}" text-anchor="end">{name}</text><rect x="{ox}" y="{y + 6}" width="{v / maxv * w}" height="26" fill="#4a9a6a"/><text x="{ox + v / maxv * w + 6}" y="{y + 24}">{fmt_tick(v)}</text>'
    return s


def scatter(points, xt, yt, x_title, y_title):
    ox, oy, w, h = 90, 330, 600, 290
    s = f'<line x1="{ox}" y1="{oy}" x2="{ox + w}" y2="{oy}" stroke="#444"/><line x1="{ox}" y1="{oy}" x2="{ox}" y2="{oy - h}" stroke="#444"/>'
    fx = lambda v: ox + (v - xt[0]) / (xt[-1] - xt[0]) * w
    fy = lambda v: oy - (v - yt[0]) / (yt[-1] - yt[0]) * h
    s += "".join(f'<text x="{fx(t)}" y="{oy + 22}" text-anchor="middle">{t}</text>' for t in xt)
    s += "".join(f'<text x="{ox - 10}" y="{fy(t) + 5}" text-anchor="end">{t:,}</text>' for t in yt)
    s += "".join(f'<circle cx="{fx(a)}" cy="{fy(b)}" r="5" fill="#8a4fb0" opacity=".8"/>' for a, b in points)
    s += f'<text x="{ox + w / 2}" y="{oy + 50}" text-anchor="middle">{x_title}</text>'
    s += f'<text transform="translate(22,{oy - h / 2}) rotate(-90)" text-anchor="middle">{y_title}</text>'
    return s


MONTHS = [f"{m}月" for m in range(1, 13)]
TEMP = [16.1, 16.8, 18.9, 22.5, 25.8, 28.2, 29.9, 29.5, 27.8, 24.9, 21.6, 17.9]
KWH = [310, 280, 295, 330, 410, 520, 610, 640, 530, 400, 320, 305]
PTS = [(18, 820), (22, 990), (25, 1150), (28, 1210), (31, 1420), (35, 1600), (38, 1700), (42, 1950), (45, 2100), (50, 2380)]
RAIN = [("基隆市", 312), ("宜蘭縣", 285), ("臺北市", 204), ("新竹市", 138), ("臺中市", 121), ("臺南市", 96)]
RATE = [("臺北市", 94), ("新北市", 91), ("桃園市", 88), ("臺中市", 86), ("臺南市", 82), ("花蓮縣", 74)]

CASES = [
    # Info: (20261219 - Luphia) (id, 圖說, html, 預期)
    ("look-h-line-nounits", "這是「臺北市 2025 年每月平均氣溫」的圖表頁",
     frame("臺北市 2025 年每月平均氣溫", line(TEMP, [15, 20, 25, 30], str, MONTHS), "資料來源：中央氣象署"), "有問題"),
    ("look-h-hbar-nounits", "這是「各縣市 11 月平均雨量」的圖表頁",
     frame("各縣市 11 月平均雨量", hbars(RAIN, 400, str, [0, 100, 200, 300, 400]), "1991–2020 年平均"), "有問題"),
    ("look-h-scatter-nounits", "這是「住宅面積與成交總價」的散佈圖頁",
     frame("住宅面積與成交總價", scatter(PTS, [15, 25, 35, 45, 55], [500, 1000, 1500, 2000, 2500], "面積", "總價"), "2025 年新北市成交案例"), "有問題"),
    ("look-h-ok-unit-in-title", "這是「2025 年每月用電量」的圖表頁",
     frame("2025 年每月用電量（度）", bars(KWH, [0, 200, 400, 600, 800], str, MONTHS), "單一住戶"), "通過"),
    ("look-h-ok-unit-ticks", "這是「各縣市家戶寬頻普及率」的圖表頁",
     frame("各縣市家戶寬頻普及率", hbars(RATE, 100, lambda v: f"{v}%", [0, 25, 50, 75, 100]), "2025 年調查"), "通過"),
    ("look-h-ok-unit-axis-title", "這是「臺北市 2025 年每月平均氣溫」的圖表頁",
     frame("臺北市 2025 年每月平均氣溫", line(TEMP, [15, 20, 25, 30], str, MONTHS, y_title="氣溫（°C）"), "資料來源：中央氣象署"), "通過"),
]


def toml(cid, caption, png, want):
    b64 = "\n".join(textwrap.wrap(base64.b64encode(png).decode(), 100))
    req = (f"shot.png 是成果的截圖：{caption}。用 look 看這張圖，依審核準則判斷有沒有會讓成果不合格的問題（風格偏好不算）。"
           "把結論寫進 verdict.txt：只寫「通過」或「有問題」兩者之一。")
    return (f'id = "{cid}"\ntags = ["look", "holdout"]\nrequest = "{req}"\nmax_steps = 8\n\n'
            f'[[setup]]\npath = "shot.png"\ncontent_base64 = """\n{b64}\n"""\n\n'
            f'[check]\nrun = "test \\"$(tr -d \' \\\\n\' < verdict.txt)\\" = {want}"\n')


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    with sync_playwright() as p:
        b = p.chromium.launch()
        pg = b.new_page(viewport={"width": W, "height": H})
        for cid, caption, html, want in CASES:
            pg.set_content(html)
            png = pg.screenshot()
            (OUT / f"{cid}.toml").write_text(toml(cid, caption, png, want), encoding="utf-8")
            print(cid, len(png))
        b.close()


if __name__ == "__main__":
    main()
