(() => {
  "use strict";
  const root = document.documentElement;
  const flow = document.getElementById("gate-flow");
  const error = document.getElementById("gate-error");
  const title = document.getElementById("gate-title");
  const hint = document.getElementById("gate-hint");
  const page = location.pathname.split("/").pop();
  const query = new URLSearchParams(location.search);
  let busy = false;

  function appearance() {
    document.querySelectorAll(".account-choice").forEach(button => {
      const pref = button.dataset.preference;
      const fallback = pref === "density" ? "normal" : pref === "style" ? "pixel" : "system";
      button.setAttribute("aria-pressed", String(button.value === (root.dataset[pref] || fallback)));
    });
  }
  appearance();
  window.addEventListener("halo-prefs", appearance);

  async function api(op, body = null) {
    const response = await fetch("/api/v1/browser/" + op, {
      method: "POST", credentials: "same-origin", redirect: "error", cache: "no-store",
      headers: {"Content-Type": "application/json", "X-Gate-Browser": "1"},
      body: JSON.stringify(body)
    });
    if (!response.ok) throw Object.assign(new Error(), {status: response.status});
    return response.json();
  }

  function show(heading, detail = "") {
    document.title = heading + " · Gate";
    title.textContent = heading;
    hint.textContent = detail;
    error.textContent = "";
    flow.replaceChildren();
  }
  function el(tag, label, cls) {
    const item = document.createElement(tag);
    if (label) item.textContent = label;
    if (cls) item.className = cls;
    return item;
  }
  function link(label, href) {
    const item = el("a", label);
    item.href = href;
    flow.append(item);
  }
  async function run(action) {
    if (busy) return;
    busy = true;
    flow.setAttribute("aria-busy","true");
    error.textContent = "";
    try {
      await action();
    } catch (e) {
      error.textContent = e.name === "NotAllowedError" ? "Passkey request cancelled. Try again."
        : e.userMessage || ({
          400: "Gate couldn’t accept that request. Check the details and try again.",
          401: "Your session expired. Sign in again.",
          403: "Your account doesn’t have permission to do this.",
          429: "Too many attempts. Wait a moment before trying again."
        })[e.status] || "Couldn’t reach Gate. Please try again.";
      if (!flow.querySelector("button") || e.status === 401) link("Return to Gate", "/");
    } finally {
      busy = false;
      flow.removeAttribute("aria-busy");
    }
  }
  function button(label, action, primary = false, target = flow) {
    const item = el("button", label, primary ? "id-btn primary" : "id-btn");
    item.type = "button";
    item.onclick = () => run(action);
    target.append(item);
    return item;
  }
  function form(fields, label, submit) {
    const box = el("form", "", "id-form");
    box.method = "post";
    const inputs = fields.map(([caption, autocomplete, type = "text", value = ""]) => {
      const field = el("label",caption,"id-field");
      const input = el("input");
      Object.assign(input,{required:true, type, autocomplete, value, autocapitalize:"none", spellcheck:false});
      if (autocomplete === "one-time-code" && type === "text") {
        input.inputMode = "numeric";
        input.pattern = "[0-9]{6,8}";
      }
      field.append(input);
      box.append(field);
      return input;
    });
    const ok = el("button",label,"id-btn primary");
    ok.type = "submit";
    box.append(ok);
    box.onsubmit = event => {
      event.preventDefault();
      run(() => submit(...inputs.map(field => field.value)));
    };
    flow.append(box);
    inputs[0].focus();
  }
  const problem = userMessage => Object.assign(new Error(), {userMessage});

  async function webauthn(challenge, create) {
    const pk = window.PublicKeyCredential;
    const parse = create ? pk?.parseCreationOptionsFromJSON : pk?.parseRequestOptionsFromJSON;
    if (!parse) throw problem("Use a current browser with passkey support over HTTPS.");
    const publicKey = parse.call(pk, challenge.publicKey);
    const credential = await navigator.credentials[create ? "create" : "get"]({publicKey});
    if (!credential) throw problem("No passkey selected.");
    return credential.toJSON();
  }

  const methods = {
    password: "Password", passwordmfa: "Authenticator & password",
    passwordbackupcode: "Backup code & password", passwordsecuritykey: "Security key & password",
    passkey: "Passkey", securitykey: "Security key", totp: "Authenticator code", backupcode: "Backup code"
  };
  function login(done, username = "") {
    show("Sign in", "Use your Gate account to continue.");
    form([["Username","username","text",username]],"Continue",async name => {
      const state = await api("login",name);
      await challenge(state,done,name);
    });
    link("Use a recovery code", "/auth/reset");
  }
  async function challenge(state, done, name = "") {
    const next = async step => challenge(await api("step",step), done, name);
    if (state.success) return done();
    if (state.denied !== undefined) {
      login(done, name);
      error.textContent = "Sign-in failed. Check your details and try again.";
      return;
    }
    const options = state.choose || state.continue || [];
    const key = item => typeof item === "string" ? item : Object.keys(item)[0];
    const supported = options.filter(item => Object.hasOwn(methods,key(item)));
    if (!supported.length) throw problem("No supported sign-in method is available for this account.");
    const select = item => {
      if (state.choose) return next({begin:item});
      const kind = key(item);
      const send = value => next({cred:{[kind]:value}});
      show("Verify your identity",name);
      if (kind === "passkey" || kind === "securitykey") {
        button("Use " + methods[kind].toLowerCase(), async () => send(await webauthn(item[kind],false)),true);
      } else {
        const password = kind === "password";
        form([[methods[kind],password ? "current-password" : "one-time-code",kind === "totp" ? "text" : "password"]],
          "Continue", value => send(kind === "totp" ? Number(value) : value));
      }
      button("Start over", () => login(done));
    };
    if (supported.length === 1) return select(supported[0]);
    show("Choose how to sign in",name);
    for (const item of supported) button(methods[key(item)],() => select(item));
    button("Start over", () => login(done));
  }

  async function authorize(fresh = false) {
    const request = Object.fromEntries(query);
    if (request.max_age !== undefined) request.max_age = Number(request.max_age);
    if (fresh) {
      if (request.prompt) request.prompt = request.prompt.split(" ").filter(p => p !== "login").join(" ");
      if (!request.prompt) delete request.prompt;
      if (request.max_age === 0) delete request.max_age;
    }
    const redirect = result => {
      if (!result.redirect) throw problem("Gate did not return a callback address.");
      location.replace(result.redirect);
    };
    let result;
    try {
      result = await api("authorize",request);
    } catch (e) {
      if (e.status === 401 && !fresh && request.prompt !== "none") {
        return login(() => authorize(true), request.login_hint || "");
      }
      throw e;
    }
    const consent = result.ConsentRequested;
    if (!consent) return redirect(result);
    show("Allow access?",consent.client_name + " is requesting access to your Gate account.");
    const list = el("ul");
    for (const scope of new Set([...consent.scopes, ...consent.pii_scopes])) list.append(el("li",scope));
    flow.append(list);
    for (const op of ["permit","reject"]) {
      button(op === "permit" ? "Allow" : "Deny",async () => redirect(await api(op,consent.consent_token)),op === "permit");
    }
  }

  function base32(bytes) {
    const alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let out = "", bits = 0, acc = 0;
    for (const byte of bytes) {
      acc = (acc << 8) | byte;
      bits += 8;
      while (bits >= 5) out += alphabet[(acc >>> (bits -= 5)) & 31];
    }
    return bits ? out + alphabet[(acc << (5 - bits)) & 31] : out;
  }

  function editor([session, initial]) {
    const update = async command => {
      const status = await api("update",[command,session]);
      render(status);
    };
    const cancelMethod = () => button("Back", () => update("cancelmfareg"));
    function render(status) {
      const reg = status.mfaregstate;
      const name = status.spn;
      if (reg.Passkey || reg.AttestedPasskey) {
        show("Add a passkey", name);
        form([["Passkey name","off"]],"Create passkey",async tag => {
          const key = await webauthn(reg.Passkey || reg.AttestedPasskey,true);
          await update({[reg.Passkey ? "passkeyfinish" : "attestedpasskeyfinish"]:[tag,key]});
        });
        cancelMethod();
        return;
      }
      if (reg.TotpCheck || reg === "TotpTryAgain" || reg.TotpNameTryAgain !== undefined) {
        show("Set up an authenticator",name);
        const info = reg.TotpCheck;
        if (info) {
          flow.append(el("p","Enter this setup key in your authenticator (" + info.algo.toUpperCase() + ", " + info.digits + " digits, " + info.step + " seconds)."));
          flow.append(el("code",base32(info.secret),"id-secret-banner"));
        } else error.textContent = reg === "TotpTryAgain" ? "Incorrect code. Try again." : "Choose another device name.";
        form([["Device name","off"],["Authenticator code","one-time-code"]],"Verify",(tag,code) => update({totpverify:[Number(code),tag]}));
        cancelMethod();
        return;
      }
      if (reg === "TotpInvalidSha1") {
        show("Incompatible authenticator","Use an authenticator that supports the required algorithm.");
        cancelMethod();
        return;
      }
      if (reg.BackupCodes) {
        show("Save your backup codes","Store them somewhere safe. They won’t be shown again.");
        flow.append(el("pre",reg.BackupCodes.join("\n"),"id-secret-banner"));
        button("I’ve saved the codes",() => render({...status,mfaregstate:"None"}),true);
        return;
      }
      show("Sign-in methods",name);
      for (const kind of ["passkeys","attested_passkeys"]) {
        const prefix = kind === "passkeys" ? "passkey" : "attestedpasskey";
        const access = status[kind + "_state"];
        for (const entry of status[kind]) {
          const row = el("div",entry.tag,"gate-method");
          if (["Modifiable","DeleteOnly"].includes(access)) button("Remove",() => update({[prefix+"remove"]:entry.uuid}),false,row);
          flow.append(row);
        }
        if (access === "Modifiable") button(kind === "passkeys" ? "Add passkey" : "Add attested passkey",() => update(prefix+"init"));
      }
      if (status.primary_state === "Modifiable") {
        button(status.primary ? "Change password" : "Set password",() => {
          show("Set password",name);
          form([["New password","new-password","password"],["Confirm password","new-password","password"]],"Apply",async (password,repeat) => {
            if (password !== repeat) throw problem("The passwords don’t match.");
            try { await update({password}); }
            catch (e) {
              if (e.status === 400) throw problem("Password not accepted. Try a longer, unique passphrase.");
              throw e;
            }
          });
          button("Back",() => render(status));
        });
        if (status.primary) {
          const mfa = status.primary.type_?.PasswordMfa;
          for (const tag of mfa?.[0] || []) button("Remove authenticator · " + tag,() => update({totpremove:tag}));
          button("Add authenticator", () => update("totpgenerate"));
          if (mfa) button(mfa[2] ? "Replace backup codes" : "Generate backup codes",() => update("backupcodegenerate"));
        }
      }
      if (status.primary && ["Modifiable","DeleteOnly"].includes(status.primary_state))
        button("Remove password and linked factors", () => update("primaryremove"));
      for (const warning of status.warnings) flow.append(el("p",warning.replace(/([a-z])([A-Z])/g,"$1 $2"),"mute"));
      button("Save changes",async () => {
        await api("commit",session);
        show("Sign-in methods saved",name);
        link("Continue to Gate","/");
      },true).disabled = !status.can_commit || !status.dirty;
      button("Discard changes",async () => {
        await api("cancel",session);
        location.replace("/");
      });
    }
    render(initial);
  }

  async function deviceFlow(sub, initialCode) {
    const enterCode = (prefill = "") => {
      show("Authorize a CLI device", "Signed in as " + sub + ". Enter the code shown in your terminal.");
      form([["Device code", "off", "text", prefill]], "Continue", async code => {
        await verifyDevice(code.trim());
      });
      button("Cancel", () => location.replace("/"));
    };

    const verifyDevice = async rawCode => {
      const resp = await fetch("/api/v1/auth/device/info?user_code=" + encodeURIComponent(rawCode), {
        credentials: "same-origin", cache: "no-store"
      });
      if (resp.status === 401) return login(cli);
      if (resp.status === 404) {
        enterCode(rawCode);
        throw problem("That code is invalid or expired. Check your terminal and try again.");
      }
      if (!resp.ok) throw problem("Couldn’t verify that device code.");
      const info = await resp.json();
      const scopeText = info.client_id === "gate"
        ? "Continue as " + sub + " to grant Gate SSO access across Servworks CLIs only if your terminal shows code " + info.user_code + "."
        : "Continue as " + sub + " to grant access only to " + info.client_id + " if your terminal shows code " + info.user_code + ".";
      show("Authorize " + info.client_id + " CLI?", scopeText);
      flow.append(el("pre", info.user_code, "id-secret-banner"));
      const maxTtl = Number(info.max_ttl_seconds) || 30 * 86400;
      const reqTtl = Math.min(Number(info.ttl_seconds) || maxTtl, maxTtl);
      const ttlLabel = el("label", "Token lifetime", "id-field");
      const ttlSel = document.createElement("select");
      const presets = [
        [3600, "1 hour"],
        [86400, "24 hours"],
        [7 * 86400, "7 days"],
        [30 * 86400, "30 days"],
      ].filter(([s]) => s <= maxTtl);
      if (!presets.some(([s]) => s === reqTtl)) {
        const hrs = Math.round(reqTtl / 3600);
        presets.push([reqTtl, hrs >= 24 ? Math.round(reqTtl / 86400) + " days (requested)" : hrs + " hours (requested)"]);
        presets.sort((a, b) => a[0] - b[0]);
      }
      for (const [secs, text] of presets) {
        const opt = document.createElement("option");
        opt.value = String(secs);
        opt.textContent = text;
        if (secs === reqTtl) opt.selected = true;
        ttlSel.append(opt);
      }
      ttlLabel.append(ttlSel);
      flow.append(ttlLabel);
      button("Allow", async () => {
        const chosenTtl = Number(ttlSel.value) || reqTtl;
        const res = await fetch("/api/v1/auth/device/approve", {
          method: "POST", credentials: "same-origin", cache: "no-store",
          headers: {"Content-Type": "application/json", "X-Gate-Browser": "1"},
          body: JSON.stringify({user_code: info.user_code, ttl_seconds: chosenTtl})
        });
        if (!res.ok) throw problem("Couldn’t authorize this device. Start again in your terminal.");
        show("Device authorized", "You can close this tab and return to your terminal.");
        link("Return to Gate", "/");
      }, true);
      button("Deny", async () => {
        await fetch("/api/v1/auth/device/deny", {
          method: "POST", credentials: "same-origin", cache: "no-store",
          headers: {"Content-Type": "application/json", "X-Gate-Browser": "1"},
          body: JSON.stringify({user_code: info.user_code})
        });
        show("Access denied", "You declined the device sign-in request. No access was granted.");
        link("Return to Gate", "/");
      });
    };

    if (initialCode) return verifyDevice(initialCode);
    enterCode("");
  }

  async function cli() {
    const who = await fetch("/api/v1/auth/whoami", {credentials: "same-origin", cache:"no-store"});
    if (who.status === 401) return login(cli);
    if (!who.ok) throw problem("Couldn’t load your Gate account.");
    const {sub} = await who.json();
    if (!query.has("callback")) {
      return deviceFlow(sub, (query.get("user_code") || "").trim());
    }
    show("Sign in to the CLI?", "Continue as " + sub + " only if you started this login in your terminal.");
    button("Allow",async () => {
      const result = await fetch("/api/v1/auth/cli-login?" + query, {
        method:"POST", credentials:"same-origin", headers:{"X-Gate-Browser":"1"}, redirect:"error"
      });
      if (!result.ok) throw problem("Couldn’t authorize this CLI request. Start again in your terminal.");
      location.replace((await result.json()).redirect);
    },true);
    button("Cancel",() => location.replace("/"));
  }

  async function profile() {
    try {
      const state = await api("reauth");
      await challenge(state,async () => editor(await api("profile")));
    } catch (e) {
      if (e.status !== 401) throw e;
      login(profile);
    }
  }
  run(async () => {
    switch (page) {
      case "authorize": return authorize();
      case "cli": return cli();
      case "callback":
        show("Access denied", "You declined the sign-in request. No access was granted.");
        link("Return to Gate", "/");
        break;
      case "profile": return profile();
      case "reset": {
        const code = new URLSearchParams(location.hash.slice(1)).get("token") || query.get("token");
        history.replaceState(null,"","/auth/reset");
        show("Recover your account","Use the recovery code issued by your administrator.");
        form([["Recovery code","off","password",code || ""]],"Continue",async token => {
          editor(await api("reset",token.trim()));
        });
        link("Back to sign in","/");
        break;
      }
      case "logout":
        show("Signing out…");
        await api("logout");
        location.replace("/_/auth/sign_out?rd=/auth/signed-out");
        break;
      case "signed-out":
        show("Signed out","Your Gate session has ended.");
        link("Sign in again","/");
        break;
      default: login(() => location.replace("/"));
    }
  });
})();
