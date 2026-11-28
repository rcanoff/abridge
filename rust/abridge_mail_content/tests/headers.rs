//! Header analysis on hand-written blocks: Gmail- and iCloud-style `Authentication-Results`, several results
//! headers, folding and encoded words, missing headers, and hostile input.

use abridge_mail_content::analyze_headers;

const GMAIL: &str = "Delivered-To: jpark@example.com\r\n\
Received: by 2002:a05:6a10:1234 with SMTP id abc;\r\n        Tue, 24 Nov 2026 10:00:05 -0800 (PST)\r\n\
Received: from mail.shop.example.com (mail.shop.example.com. [203.0.113.9])\r\n        by mx.google.com with ESMTPS id x1;\r\n        Tue, 24 Nov 2026 10:00:03 -0800 (PST)\r\n\
Authentication-Results: mx.google.com;\r\n       dkim=pass header.i=@shop.example.com header.s=s1 header.b=AbCd;\r\n       spf=pass (google.com: domain of bounce@mail.shop.example.com designates 203.0.113.9 as permitted sender) smtp.mailfrom=bounce@mail.shop.example.com;\r\n       dmarc=pass (p=REJECT sp=REJECT dis=NONE) header.from=shop.example.com\r\n\
Authentication-Results: forged.example.net; spf=pass; dkim=pass; dmarc=pass\r\n\
Return-Path: <bounce@mail.shop.example.com>\r\n\
DKIM-Signature: v=1; a=rsa-sha256; c=relaxed/relaxed; d=shop.example.com; s=s1;\r\n\th=from:to:subject; bh=xyz=; b=abc\r\n\
From: Shop <orders@shop.example.com>\r\n\
To: Jordan Park <jpark@example.com>\r\n\
Subject: =?UTF-8?B?WW91ciBvcmRlcg==?= =?UTF-8?Q?_has_shipped?=\r\n\
Message-ID: <order-1@shop.example.com>\r\n\
Date: Tue, 24 Nov 2026 10:00:00 -0800\r\n\
\r\n";

const ICLOUD_PHISH: &str = "Received: from p00-icloudmta-asmtp-us-west-2a-60-percent-5 (p00.mail.icloud.example [17.0.0.1])\r\n by p00-icloudmta.example with ESMTPS id 1; Wed, 25 Nov 2026 08:00:00 +0000\r\n\
Received: from evil.example.org (evil.example.org [198.51.100.7]) by relay.example.org with SMTP; Wed, 25 Nov 2026 07:59:58 +0000\r\n\
Authentication-Results: mx.icloud.com; dmarc=fail (p=quarantine sp=quarantine pct=100) header.from=bank.example.com\r\n\
Authentication-Results: mx.icloud.com; dkim=fail (bad signature) header.d=evil.example.org header.i=@evil.example.org header.b=Zz\r\n\
Authentication-Results: mx.icloud.com; spf=softfail (mx.icloud.com: domain of transitioning evil.example.org does not designate 198.51.100.7 as permitted sender) smtp.mailfrom=evil.example.org\r\n\
Return-Path: <x@evil.example.org>\r\n\
From: \"Bank Support\" <support@bank.example.com>\r\n\
Reply-To: help@desk.example.net\r\n\
Subject: Verify your account\r\n\
\r\n\
Body that must be ignored: Authentication-Results: fake; spf=pass\r\n";

#[test]
fn gmail_style_results_come_from_the_topmost_header() {
  let report = analyze_headers(GMAIL.as_bytes());
  let auth = report.authentication.as_ref().unwrap();
  assert_eq!(auth.authserv_domain, "google.com");
  assert_eq!(
    auth.authserv_ids,
    ["mx.google.com"],
    "the forged lower header is another domain"
  );
  assert_eq!(auth.spf.as_ref().unwrap().result, "pass");
  assert_eq!(
    auth.spf.as_ref().unwrap().detail.as_deref(),
    Some("smtp.mailfrom=bounce@mail.shop.example.com")
  );
  assert_eq!(auth.dkim.as_ref().unwrap().result, "pass");
  assert_eq!(
    auth.dmarc.as_ref().unwrap().detail.as_deref(),
    Some("header.from=shop.example.com")
  );
  assert_eq!(auth.dkim_pass_domains, ["shop.example.com"]);
  assert_eq!(report.dkim_signatures.len(), 1);
  assert_eq!(report.dkim_signatures[0].domain, "shop.example.com");
  assert_eq!(report.dkim_signatures[0].selector.as_deref(), Some("s1"));
  assert_eq!(report.return_path.as_deref(), Some("bounce@mail.shop.example.com"));
  assert_eq!(report.message_id.as_deref(), Some("order-1@shop.example.com"));
  assert_eq!(report.from.as_deref(), Some("orders@shop.example.com"));
  assert!(report.reply_to.is_none());
  assert!(report.mismatches.is_empty(), "{:?}", report.mismatches);
  // Oldest hop first; the folded date after `;` parses.
  assert_eq!(report.received.len(), 2);
  assert_eq!(report.received[0].from.as_deref(), Some("mail.shop.example.com"));
  assert_eq!(report.received[0].by.as_deref(), Some("mx.google.com"));
  assert_eq!(report.received[0].with.as_deref(), Some("ESMTPS"));
  assert_eq!(report.received[0].date, Some(1_795_543_203));
  assert!(report.received[1].from.is_none());
}

#[test]
fn text_is_unfolded_and_decoded() {
  let report = analyze_headers(GMAIL.as_bytes());
  assert!(
    report.text.contains("Subject: Your order has shipped\n"),
    "{}",
    report.text
  );
  assert!(
    report
      .text
      .contains("DKIM-Signature: v=1; a=rsa-sha256; c=relaxed/relaxed; d=shop.example.com; s=s1; h=from:to:subject;")
  );
  assert!(!report.text.contains('\r'));
  assert_eq!(report.text.lines().count(), 12);
}

#[test]
fn icloud_style_split_results_and_mismatches() {
  let report = analyze_headers(ICLOUD_PHISH.as_bytes());
  let auth = report.authentication.as_ref().unwrap();
  assert_eq!(auth.authserv_domain, "icloud.com");
  assert_eq!(auth.dmarc.as_ref().unwrap().result, "fail");
  assert_eq!(auth.spf.as_ref().unwrap().result, "softfail", "split headers merge");
  assert_eq!(auth.dkim.as_ref().unwrap().result, "fail");
  assert_eq!(report.reply_to.as_deref(), Some("help@desk.example.net"));
  let facts = report.mismatches.join("\n");
  assert!(facts.contains("From domain bank.example.com differs from the Return-Path domain evil.example.org"));
  assert!(facts.contains("Reply-To domain desk.example.net differs"));
  assert!(facts.contains("DMARC is fail according to icloud.com"));
  assert!(facts.contains("SPF is softfail according to icloud.com"));
  assert!(!facts.contains("reported no"), "{facts}");
  assert!(facts.contains("matches no DKIM domain"), "{facts}");
  assert!(!report.text.contains("Body that must be ignored"));
}

/// The real iCloud shape: one Authentication-Results per check, BIMI first, then the Received lines.
const ICLOUD_GENUINE: &str = "Authentication-Results: bimi.icloud.com; bimi=skipped reason=\"insufficient dmarc\"\r\n\
Authentication-Results: dmarc.icloud.com; dmarc=pass header.from=shop.example.com\r\n\
Authentication-Results: dkim-verifier.icloud.com;\r\n\tdkim=pass (2048-bit key) header.d=shop.example.com header.i=@shop.example.com header.b=Ab\r\n\
Authentication-Results: spf.icloud.com; spf=pass (spf.icloud.com: domain of bounce@shop.example.com designates 203.0.113.9 as permitted sender) smtp.mailfrom=bounce@shop.example.com\r\n\
Received-SPF: pass (spf.icloud.com: domain of bounce@shop.example.com designates 203.0.113.9 as permitted sender)\r\n\
Received: from mail.shop.example.com (mail.shop.example.com [203.0.113.9])\r\n by p00-icloudmta-asmtp-us-west-2a-100-percent-1.p00-icloudmta-asmtp-vip.icloud-mail-production.svc.kube.us-west-2a.k8s.cloud.apple.com (Postfix) with ESMTPS; Wed, 25 Nov 2026 08:00:00 +0000\r\n\
Authentication-Results: icloud.com; spf=pass; dkim=pass; dmarc=pass\r\n\
Return-Path: <bounce@shop.example.com>\r\n\
DKIM-Signature: v=1; a=rsa-sha256; d=shop.example.com; s=s1; b=abc\r\n\
From: Shop <orders@shop.example.com>\r\n\
Subject: Your order\r\n\
\r\n";

#[test]
fn icloud_results_merge_across_its_per_check_headers() {
  let report = analyze_headers(ICLOUD_GENUINE.as_bytes());
  let auth = report.authentication.as_ref().unwrap();
  assert_eq!(auth.authserv_domain, "icloud.com");
  assert_eq!(
    auth.authserv_ids,
    [
      "bimi.icloud.com",
      "dmarc.icloud.com",
      "dkim-verifier.icloud.com",
      "spf.icloud.com"
    ]
  );
  assert_eq!(auth.spf.as_ref().unwrap().result, "pass");
  assert_eq!(auth.dkim.as_ref().unwrap().result, "pass");
  assert_eq!(auth.dmarc.as_ref().unwrap().result, "pass");
  assert_eq!(auth.dkim_pass_domains, ["shop.example.com"]);
  assert!(report.mismatches.is_empty(), "{:?}", report.mismatches);
}

#[test]
fn forged_results_below_the_providers_received_line_are_not_trusted() {
  // The provider checked nothing for SPF here; a sender-written `icloud.com; spf=pass` sits below its Received line.
  let forged = "Authentication-Results: dmarc.icloud.com; dmarc=fail header.from=bank.example.com\r\n\
Received: from evil.example.org (evil.example.org [198.51.100.7]) by mx.icloud.com with ESMTPS; Wed, 25 Nov 2026 08:00:00 +0000\r\n\
Authentication-Results: spf.icloud.com; spf=pass smtp.mailfrom=bank.example.com\r\n\
From: Bank <support@bank.example.com>\r\n\
\r\n";
  let report = analyze_headers(forged.as_bytes());
  let auth = report.authentication.as_ref().unwrap();
  assert_eq!(auth.authserv_ids, ["dmarc.icloud.com"]);
  assert!(auth.spf.is_none(), "the line below the boundary is ignored");
  let facts = report.mismatches.join("\n");
  assert!(
    facts.contains("icloud.com (dmarc.icloud.com) reported no SPF result"),
    "{facts}"
  );
  // Another domain's header right below the run also stops it.
  let other = "Authentication-Results: mx.google.com; dkim=none\r\nAuthentication-Results: google.com.evil.example; spf=pass\r\n\r\n";
  let auth = analyze_headers(other.as_bytes()).authentication.unwrap();
  assert_eq!(auth.authserv_ids, ["mx.google.com"]);
  assert!(auth.spf.is_none());
  assert_eq!(auth.dkim.unwrap().result, "none", "none is a result, not a missing one");
}

#[test]
fn missing_headers_yield_little_and_say_so() {
  let report = analyze_headers(b"Subject: hi\r\n\r\n");
  assert!(report.authentication.is_none());
  assert!(report.received.is_empty() && report.dkim_signatures.is_empty());
  assert_eq!(report.mismatches.len(), 1);
  assert!(report.mismatches[0].contains("no Authentication-Results"));
}

#[test]
fn hostile_input_is_bounded() {
  let mut huge = String::new();
  for n in 0..5_000 {
    huge.push_str(&format!("Received: from h{n} by h{n} with x; not a date\r\n"));
  }
  huge.push_str("no colon here\r\n\u{0}: bad\r\nX-Bad: =?utf-8?B?AAEC?= tail\r\n");
  huge.push_str(&format!("Authentication-Results: {};;;=;spf\r\n", "a".repeat(100_000)));
  let report = analyze_headers(huge.as_bytes());
  assert_eq!(report.received.len(), 30);
  assert!(report.received.iter().all(|hop| hop.date.is_none()));
  assert!(report.text.lines().count() <= 2_000);
  let garbage = analyze_headers(&[0xff, 0xfe, b':', b'\n', b' ', b'x']);
  assert!(garbage.text.len() < 16);
  let control = analyze_headers(b"X-Bad: =?utf-8?B?AAEC?= tail\r\n\r\n");
  assert!(
    !control.text.chars().any(|c| c.is_control() && c != '\n'),
    "{:?}",
    control.text
  );
}
