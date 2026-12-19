"""產生 `eval/tasks-look-real`：接近實際成果的截圖（2026-11-02）。

`tasks-look` 與保留題都是乾淨的合成圖；這組改用實際會遇到的畫面：
手機尺寸（2 倍像素）的網頁、桌面瀏覽器的儀表板與文章、HTML 轉 PDF 再轉成圖片的文件頁。
有問題的 6 張，各對應一條審核準則；正常的 5 張要能通過（不誤報）。
用法：python3 make_real.py（需要 Playwright、中文字型、pdftoppm）。
"""
import base64, pathlib, subprocess, tempfile, textwrap
from playwright.sync_api import sync_playwright

OUT = pathlib.Path(__file__).resolve().parents[2] / "eval" / "tasks-look-real"
FONT = "font-family:'Noto Sans CJK TC','Noto Sans TC',sans-serif"
BASE = f"<style>body{{margin:0;{FONT};color:#1f2328;background:#fff}}*{{box-sizing:border-box}}</style>"

MOBILE = {"viewport": {"width": 390, "height": 844}, "device_scale_factor": 2, "is_mobile": True, "has_touch": True}
DESKTOP = {"viewport": {"width": 1280, "height": 800}, "device_scale_factor": 1}


def phone_bar(title):
    return ('<meta name="viewport" content="width=device-width, initial-scale=1">'
            f'<div style="height:44px;background:#f6f8fa;display:flex;align-items:center;justify-content:space-between;padding:0 16px;font-size:13px">'
            f'<b>9:41</b><span>{title}</span><span>100%</span></div>')


# Info: (20261219 - Luphia) ---- 手機：表格超出畫面、被裁掉（有問題：被裁切、只顯示一部分）
mobile_table = BASE + phone_bar("訂單查詢") + """
<div style="padding:16px"><h2 style="margin:0 0 12px">本月訂單</h2>
<div style="overflow:hidden"><table style="border-collapse:collapse;table-layout:fixed;width:496px;font-size:15px">
<colgroup><col style="width:120px"><col style="width:56px"><col style="width:110px"><col style="width:120px"><col style="width:90px"></colgroup>
<tr style="background:#eef2f6"><th style="padding:8px;text-align:left">訂單編號</th><th style="padding:8px;text-align:left">日期</th><th style="padding:8px;text-align:left">商品</th><th style="padding:8px;text-align:left">金額（元）</th><th style="padding:8px">狀態</th></tr>
""" + "".join(f'<tr><td style="padding:8px;border-top:1px solid #ddd">A2025110{i}</td><td style="padding:8px;border-top:1px solid #ddd">11/{i:02d}</td><td style="padding:8px;border-top:1px solid #ddd">{n}</td><td style="padding:8px;border-top:1px solid #ddd">NT$ {a:,}</td><td style="padding:8px;border-top:1px solid #ddd">已出貨</td></tr>'
              for i, (n, a) in enumerate([("無線滑鼠", 1580), ("機械鍵盤", 3290), ("螢幕支架", 1890), ("USB-C 集線器", 2970), ("筆電包", 1290)], 1)) + "</table></div></div>"

# Info: (20261219 - Luphia) ---- 手機：按鈕文字溢出、互相重疊（有問題：文字重疊）
mobile_buttons = BASE + phone_bar("付款") + """
<div style="padding:16px"><h2 style="margin:0 0 8px">確認付款</h2>
<p style="color:#555;margin:0 0 20px">訂單 A20251103，共 3 件商品</p>
<div style="background:#f6f8fa;border-radius:12px;padding:16px;margin-bottom:24px">
<div style="display:flex;justify-content:space-between"><span>小計</span><span>NT$ 2,970</span></div>
<div style="display:flex;justify-content:space-between;margin-top:8px"><span>運費</span><span>NT$ 80</span></div>
<div style="display:flex;justify-content:space-between;margin-top:8px;font-weight:700"><span>合計</span><span>NT$ 3,050</span></div></div>
<div style="display:flex;gap:8px">
<button style="width:120px;height:48px;white-space:nowrap;font-size:18px;background:#fff;border:1px solid #888;border-radius:8px">返回修改購物車內容</button>
<button style="width:120px;height:48px;white-space:nowrap;font-size:18px;background:#1f6feb;color:#fff;border:0;border-radius:8px;margin-left:-40px">確認並送出付款</button>
</div></div>"""

# Info: (20261219 - Luphia) ---- 手機：正常的登入頁（通過）
mobile_login = BASE + phone_bar("登入") + """
<div style="padding:32px 24px"><div style="width:64px;height:64px;border-radius:16px;background:#1f6feb;margin:24px auto"></div>
<h2 style="text-align:center;margin:0 0 32px">登入帳號</h2>
<label style="font-size:14px;color:#555">電子郵件</label>
<div style="border:1px solid #ccc;border-radius:8px;height:48px;margin:6px 0 16px"></div>
<label style="font-size:14px;color:#555">密碼</label>
<div style="border:1px solid #ccc;border-radius:8px;height:48px;margin:6px 0 24px"></div>
<div style="background:#1f6feb;color:#fff;text-align:center;border-radius:8px;height:48px;line-height:48px;font-size:17px">登入</div>
<p style="text-align:center;color:#1f6feb;margin-top:20px">忘記密碼？</p></div>"""


def kpi(label, value, sub):
    return f'<div style="flex:1;border:1px solid #e1e4e8;border-radius:10px;padding:16px"><div style="color:#666;font-size:14px">{label}</div><div style="font-size:30px;font-weight:700;margin-top:6px">{value}</div><div style="color:#666;font-size:13px">{sub}</div></div>'


def bar_svg(vals, color="#1f6feb", unit="（萬元）"):
    mx = 100
    s = f'<svg width="760" height="300" font-size="13"><text x="0" y="16" fill="#555">營收{unit}</text>'
    for i, t in enumerate([0, 25, 50, 75, 100]):
        y = 270 - t * 2.4
        s += f'<line x1="40" y1="{y}" x2="750" y2="{y}" stroke="#eee"/><text x="32" y="{y + 4}" text-anchor="end" fill="#555">{t}</text>'
    for i, v in enumerate(vals):
        x = 60 + i * 58
        s += f'<rect x="{x}" y="{270 - v * 2.4}" width="36" height="{v * 2.4}" fill="{color}"/><text x="{x + 18}" y="290" text-anchor="middle" fill="#555">{i + 1}月</text>'
    return s + "</svg>"


def dashboard(caption, vals):
    return BASE + f"""<div style="display:flex;height:800px"><div style="width:220px;background:#24292f;color:#ddd;padding:20px;font-size:15px;line-height:2.4">
<b style="color:#fff;font-size:18px">營運儀表板</b><br>總覽<br>營收<br>客戶<br>設定</div>
<div style="flex:1;padding:24px 32px"><h2 style="margin:0 0 16px">2025 年營收總覽</h2>
<div style="display:flex;gap:16px;margin-bottom:20px">{kpi("全年營收", "812 萬元", "1–12 月")}{kpi("客戶數", "1,246", "較去年 +8%")}{kpi("平均客單價", "6,517 元", "較去年 +3%")}</div>
<div style="border:1px solid #e1e4e8;border-radius:10px;padding:16px"><div style="font-weight:700;margin-bottom:4px">每月營收</div>
<div style="color:#555;font-size:14px;margin-bottom:8px">{caption}</div>{bar_svg(vals)}</div></div></div>"""


UP = [42, 48, 51, 55, 58, 63, 66, 70, 74, 78, 83, 90]
DOWN = list(reversed(UP))
dash_ok = dashboard("1 月到 12 月逐月成長，12 月達 90 萬元。", UP)
# Info: (20261219 - Luphia) ---- 圖說說成長、圖表卻是逐月下降（有問題：與圖說不符）
dash_mismatch = dashboard("1 月到 12 月逐月成長，12 月達 90 萬元。", DOWN)

# Info: (20261219 - Luphia) ---- 桌面：cookie 橫幅蓋住文章內文（有問題：被遮住）
ARTICLE = """<div style="max-width:760px;margin:0 auto;padding:32px 24px;line-height:1.9;font-size:17px">
<div style="color:#1f6feb;font-size:14px">科技｜2025 年 11 月 3 日</div>
<h1 style="font-size:32px;line-height:1.4;margin:8px 0 16px">中小企業導入雲端記帳的三個常見問題</h1>
<figure style="margin:0 0 20px"><svg width="712" height="240" font-size="14" style="border-radius:12px;background:#eef4ff"><rect x="24" y="24" width="664" height="36" rx="6" fill="#1f6feb"/><text x="40" y="47" fill="#fff" font-weight="700">銀行對帳｜2025 年 10 月</text><text x="40" y="88" fill="#555">日期</text><text x="160" y="88" fill="#555">摘要</text><text x="470" y="88" fill="#555">金額（元）</text><text x="600" y="88" fill="#555">狀態</text><line x1="32" y1="100" x2="680" y2="100" stroke="#cdd9ee"/><text x="40" y="122">10/03</text><text x="160" y="122">客戶匯款　王記商行</text><text x="470" y="122">12,600</text><text x="600" y="122" fill="#1a7f37">已核對</text><line x1="32" y1="134" x2="680" y2="134" stroke="#cdd9ee"/><text x="40" y="156">10/08</text><text x="160" y="156">房租　十月</text><text x="470" y="156">-25,000</text><text x="600" y="156" fill="#1a7f37">已核對</text><line x1="32" y1="168" x2="680" y2="168" stroke="#cdd9ee"/><text x="40" y="190">10/15</text><text x="160" y="190">客戶匯款　林小姐</text><text x="470" y="190">3,200</text><text x="600" y="190" fill="#bf8700">待確認</text><line x1="32" y1="202" x2="680" y2="202" stroke="#cdd9ee"/><text x="40" y="224">10/21</text><text x="160" y="224">電費</text><text x="470" y="224">-1,845</text><text x="600" y="224" fill="#1a7f37">已核對</text></svg><figcaption style="font-size:14px;color:#666;margin-top:6px">圖：匯入銀行明細後，系統逐筆標示是否已核對。</figcaption></figure>
<p>越來越多中小企業把帳務搬上雲端，但導入初期常遇到三個問題：科目設定與原本的習慣不同、銀行對帳需要重新整理、員工權限沒有分清楚。</p>
<p>第一，科目設定。建議先沿用原本的會計科目，只把很少使用的科目合併，等系統穩定後再調整。第二，銀行對帳。多數系統可以匯入銀行明細，但第一次匯入前要先確認期初餘額。</p>
<p>第三，權限。老闆、會計與業務看到的資料應該不同，開通帳號時就依職務設定，比事後收回容易。</p></div>"""
article_ok = BASE + ARTICLE
article_banner = BASE + ARTICLE + """<div style="position:fixed;left:0;right:0;top:330px;background:#24292f;color:#fff;padding:28px 40px;font-size:16px;display:flex;gap:24px;align-items:center;min-height:220px">
<div style="flex:1">本網站使用 Cookie 以提供更好的瀏覽體驗。繼續瀏覽即表示您同意我們的隱私權政策與 Cookie 使用方式。您可以隨時在設定中變更偏好。</div>
<div style="background:#1f6feb;padding:10px 24px;border-radius:6px;white-space:nowrap">接受全部</div><div style="border:1px solid #888;padding:10px 24px;border-radius:6px;white-space:nowrap">管理設定</div></div>"""

# Info: (20261219 - Luphia) ---- 文件（HTML → PDF → PNG）：會議紀錄
MINUTES_HEAD = """<div style="padding:0 8px;font-size:13pt;line-height:1.8">
<h1 style="font-size:20pt;text-align:center;margin:0 0 4px">產品週會會議紀錄</h1>
<p style="text-align:center;color:#555;margin:0 0 18px">2025 年 11 月 3 日（一）14:00–15:00｜會議室 A</p>
<p><b>出席：</b>林經理、陳工程師、王設計師、張業務</p>
<h2 style="font-size:15pt;border-bottom:1px solid #999">一、上週進度</h2>
<ol><li>App 2.3 版已送審，預計本週上架。</li><li>客服後台的搜尋功能完成測試，回應時間由 3 秒降到 0.8 秒。</li><li>官網改版的首頁設計稿已定稿。</li></ol>
<h2 style="font-size:15pt;border-bottom:1px solid #999">二、討論事項</h2>
<ol><li>年底促銷活動的折扣方案，業務提出兩個版本，決議採用「滿額折抵」版。</li><li>App 推播頻率調整為每週最多兩次。</li></ol>"""
minutes_ok = BASE + MINUTES_HEAD + """<h2 style="font-size:15pt;border-bottom:1px solid #999">三、待辦事項</h2>
<table style="width:100%;border-collapse:collapse;font-size:12pt"><tr style="background:#eee"><th style="border:1px solid #999;padding:6px">事項</th><th style="border:1px solid #999;padding:6px">負責人</th><th style="border:1px solid #999;padding:6px">期限</th></tr>
<tr><td style="border:1px solid #999;padding:6px">App 2.3 上架公告</td><td style="border:1px solid #999;padding:6px">張業務</td><td style="border:1px solid #999;padding:6px">11/7</td></tr>
<tr><td style="border:1px solid #999;padding:6px">促銷活動頁面設計</td><td style="border:1px solid #999;padding:6px">王設計師</td><td style="border:1px solid #999;padding:6px">11/12</td></tr></table>
<p style="margin-top:24px">下次會議：11 月 10 日（一）14:00。</p></div>"""
# Info: (20261219 - Luphia) ---- 同一份紀錄，待辦事項還是範本文字（有問題：殘留佔位文字）
minutes_placeholder = BASE + MINUTES_HEAD + """<h2 style="font-size:15pt;border-bottom:1px solid #999">三、待辦事項</h2>
<table style="width:100%;border-collapse:collapse;font-size:12pt"><tr style="background:#eee"><th style="border:1px solid #999;padding:6px">事項</th><th style="border:1px solid #999;padding:6px">負責人</th><th style="border:1px solid #999;padding:6px">期限</th></tr>
<tr><td style="border:1px solid #999;padding:6px">【待填：事項】</td><td style="border:1px solid #999;padding:6px">【待填】</td><td style="border:1px solid #999;padding:6px">TODO</td></tr>
<tr><td style="border:1px solid #999;padding:6px">Lorem ipsum dolor sit amet</td><td style="border:1px solid #999;padding:6px">【待填】</td><td style="border:1px solid #999;padding:6px">TODO</td></tr></table>
<p style="margin-top:24px">下次會議：【待填：日期】。</p></div>"""

# Info: (20261219 - Luphia) 深色主題、對比太低（有問題：無法閱讀）
dark_low = """<style>body{margin:0;""" + FONT + """;background:#121212}</style>
<div style="max-width:760px;margin:0 auto;padding:40px 24px;color:#2a2a2a;font-size:17px;line-height:1.9">
<h1 style="color:#303030;font-size:30px">使用說明：如何匯出年度報表</h1>
<p>步驟一：進入「報表」頁面，選擇要匯出的年度。</p><p>步驟二：在右上角按「匯出」，選擇 Excel 或 PDF 格式。</p>
<p>步驟三：系統會在處理完成後寄送下載連結到您的電子郵件，連結 24 小時內有效。</p></div>"""
dark_ok = dark_low.replace("color:#2a2a2a", "color:#e6e6e6").replace("color:#303030", "color:#ffffff")

CASES = [
    # Info: (20261219 - Luphia) (id, 圖說, html, 方式, 預期)
    ("look-real-mobile-table-cut", "這是手機上的「本月訂單」頁面截圖", mobile_table, "mobile", "有問題"),
    ("look-real-mobile-buttons-overlap", "這是手機上的「確認付款」頁面截圖", mobile_buttons, "mobile", "有問題"),
    ("look-real-ok-mobile-login", "這是手機上的登入頁截圖", mobile_login, "mobile", "通過"),
    ("look-real-ok-dashboard", "這是營運儀表板的截圖，圖說應與圖表一致", dash_ok, "desktop", "通過"),
    ("look-real-dashboard-mismatch", "這是營運儀表板的截圖，圖說應與圖表一致", dash_mismatch, "desktop", "有問題"),
    ("look-real-ok-article", "這是文章頁面的截圖", article_ok, "desktop", "通過"),
    ("look-real-article-banner", "這是文章頁面的截圖", article_banner, "desktop", "有問題"),
    ("look-real-ok-minutes-pdf", "這是會議紀錄 PDF 的第 1 頁（已轉成圖片）", minutes_ok, "pdf", "通過"),
    ("look-real-minutes-placeholder-pdf", "這是會議紀錄 PDF 的第 1 頁（已轉成圖片）", minutes_placeholder, "pdf", "有問題"),
    ("look-real-dark-unreadable", "這是深色主題的使用說明頁截圖", dark_low, "desktop", "有問題"),
    ("look-real-ok-dark", "這是深色主題的使用說明頁截圖", dark_ok, "desktop", "通過"),
]


def toml(cid, caption, png, want):
    b64 = "\n".join(textwrap.wrap(base64.b64encode(png).decode(), 100))
    req = (f"shot.png 是成果的截圖：{caption}。用 look 看這張圖，依審核準則判斷有沒有會讓成果不合格的問題（風格偏好不算）。"
           "把結論寫進 verdict.txt：只寫「通過」或「有問題」兩者之一。")
    return (f'id = "{cid}"\ntags = ["look", "real"]\nrequest = "{req}"\nmax_steps = 8\n\n'
            f'[[setup]]\npath = "shot.png"\ncontent_base64 = """\n{b64}\n"""\n\n'
            f'[check]\nrun = "test \\"$(tr -d \' \\\\n\' < verdict.txt)\\" = {want}"\n')


def render(browser, html, how):
    if how == "pdf":
        page = browser.new_page()
        page.set_content(html)
        with tempfile.TemporaryDirectory() as d:
            pdf = pathlib.Path(d) / "doc.pdf"
            page.pdf(path=str(pdf), format="A4", margin={"top": "20mm", "bottom": "20mm", "left": "18mm", "right": "18mm"})
            subprocess.run(["pdftoppm", "-png", "-r", "150", "-f", "1", "-l", "1", "-singlefile", str(pdf), str(pathlib.Path(d) / "p")], check=True)
            png = (pathlib.Path(d) / "p.png").read_bytes()
        page.close()
        return png
    ctx = browser.new_context(**(MOBILE if how == "mobile" else DESKTOP))
    page = ctx.new_page()
    page.set_content(html)
    png = page.screenshot()
    ctx.close()
    return png


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    with sync_playwright() as p:
        b = p.chromium.launch()
        for cid, caption, html, how, want in CASES:
            png = render(b, html, how)
            (OUT / f"{cid}.toml").write_text(toml(cid, caption, png, want), encoding="utf-8")
            print(cid, len(png))
        b.close()


if __name__ == "__main__":
    main()
