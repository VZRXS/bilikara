// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

(() => {
  'use strict';

  // What the Host and the desktop shell say during a Bilibili login. Only whole
  // sentences match, so a new or changed one shows as it is and is never given
  // the meaning of another. The test reads the sentences from the Rust sources.
  const loginSentences = new Map([
    ["请使用哔哩哔哩 App 扫码，或截图后从扫一扫相册中选择", "service.scanWithBilibiliApp"],
    ["请使用哔哩哔哩 App 扫码登录", "service.scanWithBilibiliApp"],
    ["正在生成 B 站登录二维码", "service.qrPreparing"],
    ["二维码已过期，请重新生成", "service.qrExpired"],
    ["登录已过期，请重新扫码", "service.bilibiliLoginExpired"],
    ["Bilibili 已登录", "service.loggedIn"],
    ["Bilibili 已登录（设备私有存储）", "login.savedOnDevice"],
    ["BBDown 已登录", "service.bbdownLoggedIn"],
    ["已登录", "service.bbdownLoggedIn"],
    ["未登录", "service.notLoggedIn"],
    ["正在启动 BBDown 登录", "service.startingBBDownLogin"],
    ["BBDown 登录失败，请重试", "service.bbdownLoginFailed"],
    ["B 站登录请求失败，请检查网络后重试", "login.network"],
    ["B 站登录响应读取失败", "login.body"],
    ["B 站登录响应过大", "login.tooLarge"],
    ["B 站登录响应格式错误", "login.format"],
    ["B 站暂时无法完成登录，请稍后重试", "login.later"],
    ["网络连接暂时中断，正在自动重试；无需重新扫码", "login.reconnecting"],
    ["扫码成功，请在哔哩哔哩 App 中确认", "login.confirm"],
    ["B 站登录返回未知状态，请重新扫码", "login.unknownState"],
    ["无法初始化 B 站安全连接", "login.client"],
    ["B 站未返回登录二维码", "login.qrMissing"],
    ["B 站二维码地址无效", "login.qrAddress"],
    ["B 站二维码标识缺失", "login.qrKey"],
    ["B 站登录响应缺少有效凭证，请重新扫码", "login.noCredential"],
    ["无法生成二维码", "login.qrDraw"],
    ["B 站登录存储不可用；原文件已保留", "login.storage"],
    ["Bilibili 登录凭证保存或读取失败", "login.credentialFile"],
    ["无法启动登录线程", "login.thread"],
    ["请在登录窗口中完成 Bilibili 登录", "login.inWindow"],
    ["网页登录已结束，可重新打开或扫码登录", "login.webEnded"],
    ["登录已取消或被新的登录操作替代", "login.replaced"],
    ["登录信息不完整，请重新登录", "login.incomplete"],
    ["无法验证网页登录，请重试或扫码登录", "login.webVerify"],
    ["登录信息无效或已过期，请重新登录", "login.invalid"],
    ["登录已取消或登录信息无法保存，请重试", "login.notSaved"],
    ["无法开始网页登录", "login.webStart"],
    ["无法打开 Bilibili 登录窗口，请使用二维码登录", "login.windowOpen"],
    ["登录窗口已超时，请重试或扫码登录", "login.windowTimeout"],
    ["无法读取登录窗口的登录状态", "login.windowRead"],
    ["Bilibili 登录窗口已打开", "login.windowExists"],
    ["网页登录未完成，请重试", "login.webUnfinished"],
    ["环境变量 Cookie 未通过登录验证，已保留原登录状态；可在软件中重新登录", "login.environment"],
    ["退出登录失败：凭证文件无法删除", "login.logoutFile"],
    ["BBDown 登录完成，但 BBDown.data 中未检测到有效的 SESSDATA 和 bili_jct", "login.legacyData"],
  ]);
  function loginMessage(message) {
    const text = String(message || "").trim(), key = loginSentences.get(text);
    const status = text.match(/^B 站登录返回 HTTP (\d{3})$/)?.[1];
    return key ? t(key) : status ? t("login.http", {status}) : text;
  }
  // The state beside the runtime settings names Bilibili once.
  function loginTitle(message) {
    const words = loginMessage(message);
    return /Bilibili|哔哩哔哩|B ?站/.test(words) ? words : `Bilibili ${words}`;
  }
  // At its start the Host may report a refused Cookie, repaired song sources and
  // statistics that kept their old format in one text. Anything else stays whole.
  const startupCookie = "环境变量 Cookie 未通过登录验证，已保留原登录状态；可在软件中重新登录";
  const startupSources = "曲库来源配置损坏，已备份原文件并恢复默认来源";
  const startupUpgrade = /^K 歌统计这次没有升级成功(?:（([^（）]+)）)?，已照旧使用原来的格式，记录没有改动，下次启动会再试$/;
  const upgradeReasons = {"磁盘空间不足": "Full", "没有写入权限": "Denied", "文件被其他程序占用": "Busy"};
  function startupMessage(message) {
    const text = String(message || "").trim(), words = [];
    let rest = text;
    const take = (part, say) => {
      if (rest !== part && !rest.startsWith(`${part} `)) return;
      rest = rest.slice(part.length).trim();
      words.push(say());
    };
    take(startupCookie, () => loginMessage(startupCookie));
    take(startupSources, () => t("startup.sourcesRestored"));
    const upgrade = rest.match(startupUpgrade), reason = upgrade?.[1];
    if (upgrade && (!reason || Object.hasOwn(upgradeReasons, reason)))
      take(rest, () => t("startup.statsUpgrade", {reason: reason ? t(`startup.statsUpgrade${upgradeReasons[reason]}`) : ""}));
    return rest ? text : words.join(" ");
  }

  window.BilikaraLoginMessages = Object.freeze({loginMessage, loginTitle, startupMessage});
})();
