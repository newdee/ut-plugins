The AWS plugin for [UnifyTerm](https://github.com/newdee/unifyterm), 0.1.0: your EC2 machines, CloudWatch alarms and Lambda functions in one window, over the profiles of your own AWS CLI. New.

## What it does

- **Machines** (EC2): name, state, type, private and public IP, zone, launched, status checks. A machine whose status check failed or whose alarm rings is red. Filters: All, Trouble, Running, Stopped, with counts. Details: id, type, state and since when, AWS's reason, IPs, VPC, subnet, image, platform, key pair, IAM role, security groups, the status checks, tags and the machine's alarms; below, its CPU of the last 3 hours (or 1 hour).
- **Alarms** (CloudWatch, metric and composite): ringing first, then those without data. The tab shows how many ring. Filters: All, Ringing, No data, OK. Details: the condition, the evaluation, AWS's reason, the actions and the last 10 state changes.
- **Functions** (Lambda): runtime (yellow when AWS has deprecated it), invocations and errors of the last 24 hours, error rate, memory, timeout. A function with errors is red. Filters: All, Failing, Old runtimes. Details: the function's settings, the environment variables' names (never their values) and the log events of the last hour.
- **Profiles**: what your CLI knows, how each signs in (SSO, role, process, keys), who it is, and its state: signed in, SSO signed out, no credentials, or AWS's refusal. **`w`** shows or hides a profile in the other views; one always stays shown.
- With more than one profile or region shown, each view is a tree: profile, region, then the rows. `regions` in the settings adds regions, or `"all"` reads every region the account has (at most 20).
- **`u` / `x` / `r`**: start, stop or reboot the machines marked, after you confirm; one call to each profile and region.
- **`e`**: a Session Manager shell on the machine in a UnifyTerm tab. **`l`**: a function's logs as they are written; on an SSO profile, `aws sso login` in a tab. **`T`**: the row's page in the AWS console (China and GovCloud included). **`R`**: read again.
- **Agents**: the machines, alarms and functions views, and `aws_logs` (a function's log events of the last minutes). Agents change nothing.

## Things to know

- Signing in is your CLI's: the plugin keeps no key, token or password, never reads your `~/.aws` files itself, and keeps only the names of the profiles shown.
- At most 8 `aws` processes read in the background at once, however many profiles and regions are shown; details and keys you press do not wait behind them.
- AWS's error words are shown with any access key id cut.
- Checked with the real AWS CLI (2.36 and 2.31) against moto, a made-up AWS, on Windows and Linux; the plugin's tests run on Windows, Linux and macOS.

## Needs

- UnifyTerm 0.26.0 or later; 0.32.0 for the counts beside the filters, 0.40.0 for the details at half the width.
- The AWS CLI v2 ([install it](https://aws.amazon.com/cli/)), and for `e`, AWS's session-manager-plugin.

## Install

With UnifyTerm 0.26.0 or later: `ut plugin install aws`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-aws-0.1.0-<target>
ut plugin add aws -- /path/to/unifyterm-aws-0.1.0-<target>
```

Acceptance record: [`docs/acceptance-aws-0.1.0.md`](https://github.com/newdee/ut-plugins/blob/aws-v0.1.0/docs/acceptance-aws-0.1.0.md).
