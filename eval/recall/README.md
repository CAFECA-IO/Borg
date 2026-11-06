# 檢索評估集（M3）

- `knowledge/`：12 頁知識，每頁有 frontmatter（title、use_when）。
- `queries.tsv`：30 個查詢與正確頁面：24 個用頁面裡的詞或相近說法，6 個（最後 6 行）幾乎不共用字詞，只有語意相同（給 embedding 比較用）。
- 指標：前 5 筆召回率（正確頁面出現在前 5 筆的比例）。
- `borg-memory` 的測試 `recall_eval_baseline` 記錄全文檢索的基線，並在退步時失敗。embedding 混合檢索加入後，以同一份資料比較。
