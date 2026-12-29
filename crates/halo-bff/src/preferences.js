(function(){
  var COOKIE="bresilla_hue", KEY="accent-hue", ZCOOKIE="bresilla_zoom", ZKEY="site-zoom", TCOOKIE="bresilla_theme", TKEY="site-theme", SCOOKIE="bresilla_style", SKEY="site-style", DCOOKIE="bresilla_density", DKEY="site-density", NCOOKIE="bresilla_nav", NKEY="site-nav", RCOOKIE="bresilla_rail", RKEY="site-rail";
  var host=location.hostname||"";
  var shared=host==="bresilla.com"||host.endsWith(".bresilla.com");
  document.documentElement.classList.add("site-navigation-ready");
  function valid(v){if(!v)return null;var n=Number(v);return Number.isInteger(n)&&n>=0&&n<360?String(n):null;}
  function validZoom(v){if(!v)return null;var n=Number(v);return Number.isFinite(n)&&n>=0.7&&n<=2.0?Math.round(n*100)/100:null;}
  function validTheme(v){return v==="light"||v==="dark"||v==="system"?v:null;}
  function validStyle(v){if(!v)return null;var s=String(v).toLowerCase();if(s==="tsugimori")return "tsugumori";if(s==="halo"||s==="minimal")return "pixel";return s==="pixel"||s==="tsugumori"||s==="material"?s:null;}
  function validDensity(v){if(!v)return null;var d=String(v).toLowerCase();return d==="loose"||d==="normal"||d==="dense"?d:null;}
  function validNav(v){return v==="top"||v==="side"?v:null;}
  function validRail(v){return v==="collapsed"||v==="expanded"?v:null;}
  function readCookie(name){try{var p=document.cookie?document.cookie.split("; "):[];for(var i=0;i<p.length;i++){var idx=p[i].indexOf("=");if(idx!==-1&&p[i].slice(0,idx)===name)return decodeURIComponent(p[i].slice(idx+1));}}catch(_){}return null;}
  function writeCookie(name,val,maxAge){try{var a=name+"="+encodeURIComponent(val)+"; Path=/; SameSite=Lax";if(maxAge)a+="; Max-Age="+maxAge;if(shared)a+="; Domain=.bresilla.com";if(location.protocol==="https:")a+="; Secure";document.cookie=a;}catch(_){}}
  function readStorage(k){try{return localStorage.getItem(k);}catch(_){return null;}}
  function writeStorage(k,v){try{localStorage.setItem(k,v);}catch(_){}}
  var root=document.documentElement;
  function preference(cookie,key,validate,fallback){
    var saved=validate(readStorage(key))??validate(fallback), common=validate(readCookie(cookie));
    return shared?(common??saved):(saved??common);
  }
  function syncPrefs(reload){
    var legacy={};
    try{legacy=JSON.parse(readStorage("halo_prefs"))||{};}catch(_){}
    var theme=preference(TCOOKIE,TKEY,validTheme,legacy.theme)||"system";
    var style=preference(SCOOKIE,SKEY,validStyle,legacy.style)||"pixel";
    var density=preference(DCOOKIE,DKEY,validDensity,legacy.density)||"normal";
    // Only an explicit Fixed selection persists across reloads.
    var mode=shared?readCookie("bresilla_accent_mode"):readStorage("site-accent-mode");
    var fixed=mode==="fixed";
    var hue=preference(COOKIE,KEY,valid,String(legacy.accent_hue));
    var zoom=preference(ZCOOKIE,ZKEY,validZoom,legacy.zoom_pct/100)||1;
    var navLayout=preference(NCOOKIE,NKEY,validNav,legacy.nav_layout)||"top";
    var rail=preference(RCOOKIE,RKEY,validRail,legacy.rail_collapsed?"collapsed":"expanded")||"expanded";
    if(hue===null||(reload&&!fixed)){
      hue=String(hue===null?Math.floor(Math.random()*360):(Number(hue)+72+Math.floor(Math.random()*217))%360);
    }
    if(valid(readCookie(COOKIE))!==hue)writeCookie(COOKIE,hue,fixed?31536000:0);
    if(theme==="system")root.removeAttribute("data-theme");
    else root.setAttribute("data-theme",theme);
    root.setAttribute("data-style",style);
    root.setAttribute("data-density",density);
    root.setAttribute("data-nav",navLayout);
    if(rail==="collapsed")root.setAttribute("data-rail","collapsed");
    else root.removeAttribute("data-rail");
    root.dataset.hueLock=fixed?"1":"0";
    root.dataset.hue=hue;
    root.style.setProperty("--accent","hsl("+hue+" 65% 50%)");
    if(zoom===1){root.style.removeProperty("zoom");root.style.removeProperty("--site-zoom");}
    else{root.style.setProperty("zoom",String(zoom));root.style.setProperty("--site-zoom",String(zoom));}
    writeStorage(TKEY,theme);
    writeStorage(SKEY,style);
    writeStorage(DKEY,density);
    writeStorage(KEY,hue);
    writeStorage("site-accent-mode",fixed?"fixed":"shuffle");
    writeStorage(ZKEY,zoom.toFixed(2));
    writeStorage(NKEY,navLayout);
    writeStorage(RKEY,rail);
    writeStorage("halo_prefs",JSON.stringify({theme:theme,style:style,density:density,accent_hue:Number(hue),hue_locked:fixed,zoom_pct:Math.round(zoom*100),nav_layout:navLayout,rail_collapsed:rail==="collapsed"}));
    window.dispatchEvent(new Event("halo-prefs"));
  }
  var nav=performance.getEntriesByType&&performance.getEntriesByType("navigation")[0];
  syncPrefs(nav?nav.type==="reload":performance.navigation?.type===1);
  function refreshPrefs(){syncPrefs(false);}
  if(shared&&window.cookieStore)window.cookieStore.addEventListener("change",refreshPrefs);
  window.addEventListener("focus",refreshPrefs);
  window.addEventListener("pageshow",function(e){if(e.persisted)refreshPrefs();});
  window.addEventListener("storage",function(e){
    if([TKEY,SKEY,DKEY,KEY,ZKEY,NKEY,RKEY,"site-accent-mode"].includes(e.key))refreshPrefs();
  });
  function setZoom(z){
    var value=Math.min(2,Math.max(0.7,z)).toFixed(2);
    writeStorage(ZKEY,value);
    writeCookie(ZCOOKIE,value,31536000);
    refreshPrefs();
  }
  if (root.hasAttribute("data-halo-native")) {
    document.addEventListener("click", event => {
      const choice = event.target.closest("header .account-choice[data-preference]");
      if (!choice) return;
      const pref = choice.dataset.preference;
      const spec = pref === "style" ? [SCOOKIE, SKEY, validStyle]
        : pref === "density" ? [DCOOKIE, DKEY, validDensity]
        : [TCOOKIE, TKEY, validTheme];
      const value = spec[2](choice.value);
      if (!value) return;
      writeCookie(spec[0], value, 31536000);
      writeStorage(spec[1], value);
      refreshPrefs();
    });
  } else {
    document.addEventListener("keydown", function(e) {
      if(e.defaultPrevented || e.isComposing || !(e.ctrlKey || e.metaKey) || document.querySelector("dialog[open]"))return;
      var zoom=validZoom(root.style.zoom)||1;
      if(e.key==="="||e.key==="+"){e.preventDefault();setZoom(zoom+0.05);}
      else if(e.key==="-"){e.preventDefault();setZoom(zoom-0.05);}
      else if(e.key==="0"){e.preventDefault();setZoom(1);}
    });
  }
})();
