# unifyterm-aws

AWS in [UnifyTerm](https://github.com/newdee/unifyterm): your EC2 machines, CloudWatch alarms and
Lambda functions in one window, over the profiles of your own AWS CLI. Which machines run and
where, which alarm rings and why, which function fails and what its logs say; start, stop or
reboot a machine, or open a shell on it, after you confirm. Agents read machines, alarms,
functions and logs, and change nothing.

The plugin runs your `aws` (CLI v2). Signing in is the CLI's (SSO, keys, roles, a
`credential_process`, the environment): the plugin keeps no key, token or password, and never
reads or writes your `~/.aws` files itself.

## Needs

- UnifyTerm 0.26.0 or later (the tree, the numbers, the colors, the CPU chart below the details);
  with 0.32, the counts beside the filters; with 0.40, the details take half the width.
  `ut plugin install` needs 0.13.0.
- The AWS CLI v2 on PATH ([install it](https://aws.amazon.com/cli/)), or named in the settings,
  with at least one profile it can sign in with (`aws configure` or `aws configure sso`).
- For `e` (a shell on a machine): AWS's
  [session-manager-plugin](https://docs.aws.amazon.com/systems-manager/latest/userguide/session-manager-working-with-install-plugin.html)
  on PATH, and the machine managed by Systems Manager. Optional.

## Install

With UnifyTerm 0.26.0 or later: `ut plugin install aws`.

By hand: download the program for your system from the
[releases](https://github.com/newdee/ut-plugins/releases) and check it against `SHA256SUMS.txt`,
or build it (`cargo build --release -p unifyterm-aws`); on macOS and Linux `chmod +x` it, and on
macOS remove the quarantine mark (`xattr -d com.apple.quarantine unifyterm-aws-*`). Then:

```
ut plugin check -- /path/to/unifyterm-aws
ut plugin add aws -- /path/to/unifyterm-aws
```

The settings, all optional:

```toml
[plugins.aws.settings]
regions = ["us-east-1", "eu-west-1"]  # read beside each profile's own region; "all": every region
                                      # the account has (aws ec2 describe-regions), at most 20
refresh_seconds = 60                  # how often the window reads again (30 to 3600)
aws = "C:/Program Files/Amazon/AWSCLIV2/aws.exe"   # when aws is not on PATH
locale = "zh-CN"                      # over UnifyTerm's language
```

## What it does

| In UnifyTerm | What the plugin does |
|---|---|
| Tree | Each view is a tree: profile, region, then its rows. A profile's row shows when more than one is shown (or it cannot be read: signed out, no credentials, refused); a region's row when there are several, or when its list failed or was cut at 1,000. With one profile and one region, the rows are the top rows. |
| Machines | EC2 instances: name (the `Name` tag, else the id), state (running green, stopped grey, pending or stopping yellow), type, private IP, public IP, zone, launched, status checks (passed, failed). A machine whose status check failed or whose alarm rings is red. Filters: All, Trouble, Running, Stopped, each with its count. |
| Details of a machine | Id, type, state and since when, why it changed (AWS's reason), zone, IPs, VPC, subnet, image, platform, key pair, IAM role, security groups, the status checks (system, instance), profile, region; its tags and its alarms. Below, its CPU of the last 3 hours (or 1 hour), from CloudWatch. |
| Alarms | CloudWatch alarms (metric and composite), ringing first: name, state (ALARM red, INSUFFICIENT_DATA yellow, OK), since, metric, resource (its dimensions), notifications on. Filters: All, Ringing, No data, OK. The tab shows how many ring. |
| Details of an alarm | The condition (`Average > 80`), the evaluation (`2 periods of 300 s`), the state's reason (AWS's words), the actions, and the last 10 state changes (read when the cursor comes to it). |
| Functions | Lambda functions: name, runtime (yellow when AWS has deprecated it), invocations and errors of the last 24 hours, error rate, memory, timeout, last changed. A function with errors is red. Filters: All, Failing, Old runtimes. |
| Details of a function | Runtime (with the date AWS deprecated it), handler, role, memory, timeout, code size, package type, architectures, last changed, description, the last 24 hours, the environment variables' names (never their values), layers, and the log events of the last hour (the newest 200). |
| Profiles | What the CLI knows (`aws configure list-profiles`), `default` first: shown, account, identity (the ARN's last part), regions, sign-in (SSO, role, process, keys), state (signed in; SSO signed out; no credentials; refused, with AWS's words). Filters: All, Shown, Signed out. |
| Numbers | Above each view: machines in trouble, running, stopped; alarms ringing, without data, OK; functions, failing, invocations and errors of the last 24 hours. |
| `u` / `x` / `r` | Start, stop or reboot the machines marked (or the one at the cursor). You confirm; one call goes to each profile and region; the note says which machines, where. |
| `e` Shell | `aws ssm start-session` on the machine, in a UnifyTerm tab. |
| `l` Logs | On a function: its logs as they are written (`aws logs tail --follow`), in the logs view. On an SSO profile: `aws sso login` in a tab (it opens your browser). |
| `w` Show / hide | On a profile: whether the other views read it. At first only `AWS_PROFILE`'s profile, else `default`, else the first, is shown; one always stays shown. Kept in the plugin's folder. |
| `T` Console | The machine's, alarm's or function's page in the AWS console, in your browser (China and GovCloud regions included). |
| `R` Read again | Reads every profile shown now. |
| Agents | `ut mcp` gives agents the machines, alarms and functions views (`aws_read`), and `aws_logs` (a function's log events of the last minutes, 1 to 1,440, the newest 200). |

## Safe by default

- The changes the plugin makes are the ones you confirm: start, stop and reboot. It never
  terminates, creates or changes a machine, and never invokes a function.
- A run for agents only reads: it refuses actions and opens no logs to follow. No tool starts,
  stops, reboots, opens a shell or signs in.
- The plugin keeps only the names of the profiles shown. Environment variables' values are
  dropped as the function list is read: they are in no row, no details and no tool answer.
- AWS's error words are shown on one line, with any access key id (`AKIA…`, `ASIA…`) cut.
- Tags, alarm reasons and log events are written by others: they are shown as data, and agents
  are told so.
- Each call has 5 s to connect, 15 s to read and 30 s in all; a details read 7 s. Each list
  reads at most 1,000 items a profile and region, and says so when cut. However many profiles
  and regions are shown, at most 8 `aws` processes read at once; what you ask for (details, a
  key, an agent's tool) does not wait behind them.

## Not in this version

- S3, ECS, RDS, EKS, costs; invoking a function; silencing an alarm; changing, creating or
  terminating anything.
- Profiles added in the window: they are the CLI's (`aws configure`).
