import sys, json
sys.path.insert(0, ".")
import stream
for q in sys.argv[1:]:
    for best in (True, False):
        d = stream.gql({"filter": {"searchQuery": q}, "country": "US", "language": "en", "first": 1, "offerFilter": {"bestOnly": best}, "popular": False})
        for e in d["search"]["edges"]:
            n = e["node"]; print("##", q, n["content"]["title"], "bestOnly", best)
            for o in n["offers"]:
                if o["monetizationType"] in ("FLATRATE","FREE","ADS"):
                    print("  ", o["package"]["shortName"], o["package"]["clearName"], o["monetizationType"], o["presentationType"], "|", o["deeplinkRoku"], "|", o["standardWebURL"][:90])
