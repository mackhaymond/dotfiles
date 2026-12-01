// The UCLA VPN sign-in windows. `seasnet-vpn` compiles this folder into one app on
// first use and runs one window per login attempt.
//
//   (no arguments)      the Touch ID approval card (Approval.swift)
//   --web               the gateway's side of every login, and UCLA's login pages
//                       when Touch ID can't do it (Web.swift)
//   --create-key FILE   make the approval key (never overwrites), print its public half
//   --show-key FILE     print the public half
//
//   The Touch ID path runs both at once: the card, and --web hidden with "capture".
//   --web opens the gateway's login unseen and stops at the IdP (event idp, its URL);
//   the card signs that URL after a touch; vlt signs in at the IdP and answers with
//   the IdP's form, which --web posts to the gateway (do post) and carries through to
//   openconnect's callback, never shown. Where vlt can't, do show brings --web up for
//   password and Duo: at that IdP URL if vlt never sent it to UCLA (from_idp), else at
//   the gateway's login again for a fresh SAML request.
//
//   stdin   JSON lines. First the request: {"url","key","command","by","agent"} for
//           the card, {"url","reason","capture"} for --web (url: the gateway's login
//           URL). The card then takes {"do":"sign","challenge","n","url"} (url: the
//           IdP URL to sign), {"do":"problem",...}, {"do":"web"} and {"do":"done"}.
//           --web takes {"do":"show","reason"?,"from_idp"?}, the only thing that puts
//           it on screen,
//           and {"do":"post","action","fields"}: vlt's form, sent unseen to the
//           gateway's ACS. EOF closes either.
//   stdout  JSON lines {"event": ready | approved | signed | unsigned | web} from
//           the card ("n" ties a signing request to its approval; "why" goes with
//           web), and from --web: prepared | idp {"url"} | noidp | ready | delivered |
//           unknown | lost {"lost"} (a posted form that went nowhere; it stays hidden)
//           | trace
//   exit    0 done, 1 closed by the person, 4 stdin closed, 64 bad input;
//           anything else means it could not run
//
// Test and preview code is compiled only with -D TESTING, which seasnet-vpn
// never passes.
import Foundation

let arguments = CommandLine.arguments
#if TESTING
if arguments.count == 3, arguments[1] == "--self-test" { selfTest(arguments[2]) }
if arguments.count == 3, arguments[1] == "--render-previews" { renderPreviews(to: arguments[2]) }
if arguments.count == 4, arguments[1] == "--message" {
    FileHandle.standardOutput.write(Contract.message(challenge: arguments[2], url: arguments[3]) ?? Data())
    exit(0)
}
#endif
if arguments.count == 3, arguments[1] == "--create-key" { keyCommand { try EnclaveKey.create(arguments[2]) } }
if arguments.count == 3, arguments[1] == "--show-key" { keyCommand { try EnclaveKey.publicKey(arguments[2]) } }
if arguments.count == 2, arguments[1] == "--web" { runWeb() }
if arguments.count > 1 { exit(64) }
runApproval()
