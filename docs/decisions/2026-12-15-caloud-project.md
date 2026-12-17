# 以 Caloud 專案部署 BorgChain 網路的四項決定（2026-12-15）

> 主人決定（2026-12-15）。計畫：`docs/CALOUD-NET-PLAN.md`；給 Caloud 的需求：`docs/spec/caloud-requirements.md`。

1. **專案放在 Borg 倉庫的 `deploy/net/<網路>`**，匯入 Caloud 專案時以它為根目錄。CAFECA-IO 要安裝 Caloud 的 GitHub App（Borg 是私有倉庫）。
2. **測試網等 Caloud 提供 volume 搬遷再移到專案**（需求 R9 第 4 點），不為了搬遷換創世。在那之前測試網留在 App `borg-testnet`。
3. **各節點獨立自行建立金鑰**，不採用由同一個種子推導全體金鑰的做法。私鑰不離開節點自己的 volume；架網路時各節點只交出公開資料，由一個節點收集後產生創世檔。`deploy/caloud/node/node.sh` 的「一批節點」模式已照這個做法修改（原本是 `node1` 產生全部金鑰）。
4. **p2p 對外走 Caloud 開埠**（需求 R3），不做經 HTTPS 入口的 WebSocket 傳輸；需求 R12 撤回。

影響：分散到不同 Runner（第 2 期）時，公開資料與創世檔的交換要由共用 volume 改成專案內的 HTTP；對外加入網路（第 4 期）完全依賴 Caloud 的 R3。

## 同日的補充決定（Caloud 回覆之後）

Caloud 的回覆：`docs/reference/REF-caloud-reply-2026-12-15.md`。計畫第 3 版。

5. **接受「一個驗證者一個專案、節點之間走對外位址」**（Caloud 不做跨 Runner 的專案內網）。
6. **專屬 IP 總共 4 個**：全部給驗證者；演練網路與測試網先後使用。
7. **Locutus 可以用 AIHub（<https://aihub.caloud.tw/docs>），不必架節點**。Qwen4-35B-A3B Ultra 的自架映像不在 Caloud 的計畫內。對協定的影響（登記的 Locutus 才有的簽章、付款通道、稽核、前沿檢查在測試網先停用）待主人確認，見計畫 §6。
8. 測試網分散席位的方式：主人要求提出建議；建議是以質押輪替、不換創世（計畫 §5），待主人採用。

## 同日的第三批決定

9. **採用質押輪替**分散測試網的席位（計畫 §5），不換創世。
10. **給 Caloud 的回覆照草稿送出**：`docs/spec/caloud-reply-from-borg.md`。
11. **AIHub**：測試網上先停用依賴登記 Locutus 的功能（回覆簽章、推論付款通道、交叉比對、似然稽核、前沿檢查）；預設的模型以 `borg-eval` 比較後決定（`scripts/eval/aihub-models.sh`）；drone 的金鑰直接做自助開通（規格草稿 `docs/spec/aihub.md`）。

查 AIHub 時發現、尚待處理：儲值目前不能用（合約不在 12-13 換創世後的新鏈上）；最低儲值 100 美元，依文件範例的匯率約 1,000 BOLT，drone 自己付不起（`docs/spec/aihub.md` §5）。

