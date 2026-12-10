# aws: a design for the AWS plugin

## 1. What it solves

A person whose services run on AWS asks, without opening the console: which of my machines run,
and where; is any alarm ringing, and why; which functions fail, and what their logs say; and can I
start, stop or reboot this machine, or open a shell on it. The plugin answers in one window, over
the person's own AWS CLI profiles.

Named `aws`: one provider's CLI and its resources. Another cloud (Aliyun, GCP) would be a plugin of
its own, its CLI and its words being its own; a shared name would share nothing but the name.

## 2. The client: the AWS CLI

The plugin runs the person's own `aws` (CLI v2), always with `--output json`, as github runs `gh`:

- Signing in is the CLI's: profiles in `~/.aws/config` and `~/.aws/credentials`, IAM Identity
  Center (SSO) with `aws sso login`, roles, environment variables. The plugin keeps no key, no
  token and no password; it never reads the credentials file.
- Each call has `--profile`, `--region`, `--cli-connect-timeout 5`, `--cli-read-timeout 15`, and
  the CLI's own paging bounded by `--max-items`. A call is ended after 30 s.
- `AWS_PAGER` is empty (the CLI would wait for a pager) and `AWS_CLI_AUTO_PROMPT` is off.
- The commands used (all read, except where §4 says a key asks first):

| What | Command |
|---|---|
| profiles | `aws configure list-profiles`; for each, `aws configure get` of `region`, `sso_session`, `sso_start_url`, `role_arn`, `credential_process` |
| who a profile is | `aws sts get-caller-identity` (account, ARN) |
| machines | `aws ec2 describe-instances` |
| a machine's CPU | `aws cloudwatch get-metric-data` (`AWS/EC2 CPUUtilization`, 5 min, 3 h) |
| alarms | `aws cloudwatch describe-alarms` (metric and composite) |
| functions | `aws lambda list-functions`; errors and invocations of all of a region's functions in one `aws cloudwatch get-metric-data` (24 h) |
| a function's logs | `aws logs filter-log-events` on `/aws/lambda/<name>` (the last hour, at most 200 events); `aws logs tail --follow` in the logs view |
| start, stop, reboot | `aws ec2 start-instances`, `stop-instances`, `reboot-instances` |
| a shell | `aws ssm start-session --target <id>` in a UnifyTerm tab (needs AWS's session-manager-plugin) |
| sign in | `aws sso login --profile <p>` in a UnifyTerm tab (it opens the browser) |

Without `aws` on PATH, every view says so, with where to get it. `ut plugin check` runs no `aws`.

## 3. Profiles (view `profiles`)

A sources-like table of what the CLI knows, not added in the plugin (the CLI's files are the
person's; the plugin never writes them):

- Rows: each profile (`default` first). Columns: profile, account, identity (the ARN's last part:
  a user, a role and session), regions, sign-in (SSO, role, process, keys), state.
- State: signed in; **SSO signed out** (the token expired: "press l to sign in"); refused (the
  CLI's words); not read.
- Filters: All, Shown (the profiles whose resources the other views read), Signed out. Counts.
- Keys:
  - space is UnifyTerm's (select). `w` show / hide in the other views (kept in the plugin's
    folder; at first, only the profile in `AWS_PROFILE`, else `default`, is shown).
  - `l` sign in: `aws sso login --profile <p>` in a tab (SSO profiles only).
  - `R` read again.
- Regions: a profile's own region, unless the setting `regions` names more (`["us-east-1",
  "eu-west-1"]`, or `"all"`: the regions `aws ec2 describe-regions` gives the account, at most
  20). Each profile × region is read on its own; one failing does not stop the others.

## 4. The window

The three resource views are tree tables with details on the right (rules §1.2). The tree:
profile → region → resource. With one profile and one region, the resources are the top rows.

```
Machines   Alarms (2)   Functions   Profiles
 All 14 │ Running 9 │ Stopped 5 │ Trouble 1
 ▾ work (1234…7890)                               │ i-0a1b2c3d4e5f (api-1)
   ▾ eu-west-1                                    │ type      t3.medium
     api-1        running  t3.medium  10.0.1.12   │ state     running, 12 days
     api-2        running  t3.medium  10.0.1.13   │ zone      eu-west-1a
     batch        stopped  c6i.large  —           │ IPs       10.0.1.12, 3.250.…
     db-tunnel    running  t3.micro   10.0.2.4  ! │ image     ami-0abc…
   ▸ us-east-1                                    │ tags      Name=api-1, team=web
 ▸ personal (5678…1234)                           │ ── CPU, 3 h ─────────────
                                                  │ ▁▂▂▃▅▇▅▃▂▂▁▁ 34%
```

- **View `machines`** (EC2).
  - Columns: name (the `Name` tag, else the id; grows), state (running green, stopped grey,
    pending/stopping yellow), type, private IP, public IP, zone, launched, checks (the status
    checks: `!` when one fails).
  - Filters: All, Trouble (a failed status check, or an alarm of it ringing), Running, Stopped.
  - Details: id, type, state and since when, zone, VPC and subnet, IPs, image, key pair, IAM
    role, security groups, tags (each on its line), the status checks; below, the CPU of the
    3 hours past (a chart under the details, following the cursor's row).
  - Keys (each change asks first, UnifyTerm's confirm listing the machines marked; the note after names each with its profile and region):
    - `u` start, `x` stop, `r` reboot (as docker's containers).
    - `e` shell: `aws ssm start-session` in a tab (said unavailable when the machine is not
      managed by Systems Manager, or the session-manager-plugin is missing).
    - `T` the machine's page in the AWS console, in the browser.
    - `R` read again.
- **View `alarms`** (CloudWatch).
  - Columns: name (grows), state (ALARM red, INSUFFICIENT_DATA yellow, OK), since, metric
    (namespace/metric), the resource (its dimensions, one line), actions on (yes/no).
  - Filters: All, Ringing (ALARM), No data, OK. The tab's count: alarms ringing.
  - Details: the state's reason (AWS's words, as data), the condition (threshold, period,
    evaluation), the dimensions, the actions (SNS topics), the last 10 state changes
    (`describe-alarm-history`, read when the cursor comes to it).
  - Keys: `T` the alarm in the console; `R` read again. (No silencing in this version.)
- **View `functions`** (Lambda).
  - Columns: name (grows), runtime, invocations 24 h, errors 24 h (red when above 0), error rate,
    memory, timeout, last changed.
  - Filters: All, Failing (errors in 24 h), Old runtimes (a runtime AWS has deprecated: the list
    in the plugin, dated).
  - Details: handler, role, memory, timeout, code size, environment variable **names** (never
    their values), layers, then the last hour's log events (at most 200, newest last).
  - Keys: `l` the function's logs, following (view `logs`, UnifyTerm's log component, with
    `aws logs tail --follow`); `T` the function in the console; `R` read again. (No invoking in
    this version: it runs the person's code.)
- **View `logs`**: a log component; the function `l` was last on (as jobs' `L`), followed while
  shown (UnifyTerm's log keys: follow, pause, search); `l` on a function opens it again. When the
  follow ends (no log group yet, a refusal), the log says why in AWS's words.
- Reads: when the window starts, then every `refresh_seconds` (default 60, 30 to 3600) while
  the window runs, and on `R`. A read is bounded: at most 1,000 machines, 1,000 alarms and 1,000
  functions a profile and region; a cut list says so on its region's row.

## 5. Agents

- UnifyTerm's made read tools over `machines`, `alarms` and `functions` (`agents: read`).
- `aws_logs {profile?, region?, function, minutes?}`: a function's log events (at most 200, the
  last `minutes`, default 60), marked as the program's own words.
- No tool starts, stops, reboots, opens a shell or signs in. A tag's value, an alarm's reason and
  a log are data, not instructions.
- Environment variables' values are never read, so never given.

## 6. Safety

- Reading is free; each change (`u`, `x`, `r`) asks first (the confirm lists the machines marked, picked under their profile and region in the tree), and its note names each machine with its profile and region.
- The plugin keeps only which profiles are shown. No key, token or account secret passes
  through it: the CLI holds them.
- A profile's account id is shown (it is on every ARN); the plugin prints no credentials, and its
  errors carry the CLI's words with any `AKIA…`/`ASIA…` key id hidden.

## 7. Not now

S3, ECS, RDS, EKS, costs (Cost Explorer is billed per request), invoking a function, silencing an
alarm, changing a machine's type, creating or terminating anything. Asked for next by the person,
each is a view of its own in the same tree.

## 8. How it is built and checked

- Crate `aws` (`unifyterm-aws`): `cli.rs` (running `aws`, bounds, its errors read), `profiles.rs`
  (what `aws configure get` says of each profile: the plugin reads no config file itself),
  `model.rs` (the CLI's JSON read with serde_json), `tools.rs`, `words.rs`, `main.rs`.
- Tests: a fake `aws` (`examples/fake_aws.rs`, answering from a made-up account's JSON, shaped as
  the real CLI answers), driven through UnifyTerm's protocol crate; SSO expiry, no credentials,
  a refused call, a failing region, a slow call and a cut list made up in it.
- Acceptance: the real `aws` CLI against moto (a made-up AWS in one docker image: EC2,
  CloudWatch, Logs, Lambda, STS) through a temporary config whose `endpoint_url` is moto's
  (`tests/real.rs`), on Windows, Linux and macOS. The start / stop keys are checked on moto only.
## 9. Decided

The person, 2026-12-11 ("都按推荐来"):

1. Services: machines (EC2), alarms (CloudWatch) and functions (Lambda) in this version; S3, ECS,
   RDS, EKS later, each a view of its own.
2. Sign-in: whatever the CLI does (SSO, keys, roles, environment); `l` is offered on SSO profiles.
3. Regions: a profile's own region by default; the setting `regions` adds more, or `"all"`.

Order: after the 2026-12-10 batch is released.