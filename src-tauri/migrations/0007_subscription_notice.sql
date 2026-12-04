-- 刷新提示（例如来源未确认、蜜柑暂无资源）与失败原因分开存放，界面以不同样式显示
ALTER TABLE subscription ADD COLUMN last_notice TEXT;
