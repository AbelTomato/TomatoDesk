-- harness 描述符的启动上下文：驱动类型 + 非密环境变量。
--
-- 为什么 harness 单独一列而不是复用 kind：
-- kind 是传输族（acp / cli_stdout），换 harness 时它恒为 acp；真正需要分派的是
-- 「这个 harness 需要哪些环境变量、参数怎么排、配置往哪写」。用 kind 分派会让
-- 每个 harness 都长成一棵 if，驱动层就没法收敛成一个 plan()。
--
-- 为什么不加 CHECK：
-- 新版本写入的 harness 名字，旧版本读到时应当降级成 custom 而不是报错；
-- 加了 CHECK 会让降级安装直接读写失败。
ALTER TABLE agent_providers ADD COLUMN harness TEXT NOT NULL DEFAULT 'custom';

-- 只放非密变量（日志级别、wire api 之类）。密钥一律走 Windows 凭据存储：
-- 这个文件用户能直接打开，明文 token 放进来等于写在桌面上。
-- 写入层会拒绝 *_KEY / *_TOKEN / *_SECRET / *_PASSWORD 后缀，没有开关。
ALTER TABLE agent_providers ADD COLUMN env_json TEXT NOT NULL DEFAULT '[]';
