---
title: 部署到 staging
use_when: 要把網站更新到測試環境時
---
# 部署到 staging
用 rsync 把 dist/ 同步到 staging 主機，再以 pm2 restart site 重啟。
