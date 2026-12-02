import json, math, copy, os
KX=float(os.environ.get('KX',30.0)); KZ=float(os.environ.get('KZ',-17.0)); KY=float(os.environ.get('KY',60.0)); HT=float(os.environ.get('HT',0.5)); CT=float(os.environ.get('CT',0.38)); KT=float(os.environ.get('KT',0.55))
src=json.load(open('examples/arch/rivervale-castle.arch.json'))
# Crown (inner ward), CCW in (x,z). v4b: pushed 3-5 m out on the cliff sides (north, west tip,
# south) so the hero keep (13.1 x 13.6 m) and the hall fit inside; the east face it shares with the
# lower ward is unchanged.
C=[[43.1,-8.9],[26.0,-2.5],[14.5,-19.5],[27.0,-35.0],[44.5,-26.2]]
O=[[43.1,-8.9],[49.5,-2.0],[56.0,6.5],[66.0,7.3],[75.0,8.0],[76.5,-12.0],[76.0,-30.0],[60.0,-33.0],[44.5,-26.2]]  # lower ward, CW
def unit(a,b): l=math.dist(a,b); return ((b[0]-a[0])/l,(b[1]-a[1])/l)
def inward(P,e,side):
    a,b=P[e],P[(e+1)%len(P)]; d=unit(a,b); left=(d[1],-d[0]); return left if side=='left' else (-left[0],-left[1])
def against(P,e,side,depth,length,t=0.5,gap=0.05,outer=False):
    a,b=P[e],P[(e+1)%len(P)]; d=unit(a,b); n=inward(P,e,side); th=2.3 if P is C else 2.2
    off=(depth/2+gap) if outer else (th+depth/2+gap); s=-1 if outer else 1
    c=[a[0]+(b[0]-a[0])*t+n[0]*off*s, a[1]+(b[1]-a[1])*t+n[1]*off*s]
    return [round(c[0],2),round(c[1],2)], round(math.degrees(math.atan2(d[1],d[0])),2)
p=copy.deepcopy(src)
p['description']="Spur castle on the rivervale crag, modelled on Chateau Gaillard: a lower ward on the spur's broad end behind a rock-cut ditch and a twin-tower gatehouse with drawbridge, an inner ward on the crown 9 m higher reached through a staggered gate, and the keep at the crown's far west end above the cliff. Curtains follow the rock edge (agf arch contour), towers flank every corner within bowshot, the road climbs under the north wall through a palisade gate."
p['template']={
 "type":"spur castle",
 "massing":{"castle":"Chateau Gaillard (Les Andelys, 1196-98)","why":"Same site type: a narrow limestone spur with cliffs on three sides, joined to higher ground at one end. Gaillard strings its baileys along the spur, each higher and inner to the last, cuts ditches across the neck, and puts the donjon at the far end above the cliff. Our crag is the same shape at about 0.4 of its 200 x 80 m.",
   "sources":["https://en.wikipedia.org/wiki/Ch%C3%A2teau_Gaillard (baileys in sequence along the spur, rock-cut ditches, keep inside the inner bailey, site over 200 m long)","https://fr.wikipedia.org/wiki/Ch%C3%A2teau-Gaillard_(Les_Andelys) (longueur 200 m, largeur 80 m; donjon 8 m de diametre interieur, 18 m de hauteur; murailles 3-4 m)","Wikimedia Commons: Plan.Chateau.Gaillard.png (Viollet-le-Duc's plan; not downloaded here: a file download needs the owner's approval)"]},
 "details":{"castle":"Pierrefonds (towers, machicolated parapets, conical roofs) and Coucy (twin-tower gate)","why":"Their towers and gates are the best documented late-medieval details: corbelled parapets on round towers under conical slate roofs, twin towers flanking an arched gate with portcullis and drawbridge.","sources":["Viollet-le-Duc, Dictionnaire raisonne de l'architecture francaise du XIe au XVIe siecle (1854-68), articles Chateau, Porte, Tour, Machicoulis (public domain)"]},
 "second_source":{"castles":"Pembroke (promontory: inner ward with the round great keep at the tip, outer ward with a twin-towered gatehouse and barbican; keep 23 m tall, walls up to 6 m thick at the base) and Restormel (ring shell keep); FREE-ASSETS measures their scans (claude/free-assets docs/research/castle-ready-made.md)","sources":["https://en.wikipedia.org/wiki/Pembroke_Castle"]},
 "composition_seam":"A scanned castle body, kit pieces and Tripo hero pieces combine through kit_map: any piece id or kind can be served by another library's model at its plan position.",
 "also_studied":["Karlstejn (terraced tiers stepping up the hill to the great tower)","Haut-Koenigsbourg (ridge castle: lower bailey, upper castle, keep at the high end)"],
 "scale":"Our crag core is about 60 x 24 m on a 80 m long spur: the plan keeps Gaillard's sequence and proportions of wall and tower heights, not its plan size."}
# corner_deg 10: a tower at every change of direction of the curtain (coordinator 2026-11-25).
p['rules']={"fortress":True,"max_embed_m":2.5,"corner_deg":10.0}
HERO=json.load(open('examples/arch/rivervale-castle.kitmap.json'))['elements']
# Materials come from CC0-FIRST's assignment (material sheet v2, claude/cc0-first a18fe3c): one
# stone family for the curtain, towers, gate and keep; outbuildings may take the slate rubble;
# deeper warmer slate on the roofs; reed thatch on the lower-ward service buildings. When their
# machine-readable assignment lands (MATERIAL_ASSIGNMENT=<file>), its slots replace these.
assign = os.environ.get("MATERIAL_ASSIGNMENT")
p['materials'] = {
 "stone": {"pbr": "castle_stone", "world_size_m": 4.0, "target_srgb_median": [140, 127, 113], "normal_strength": 0.7,
           "note": "CC0-FIRST pick: Poly Haven castle_wall_varriation (bundled castle_stone) graded to the family target (value 0.55, saturation 0.19, sRGB 140/127/113); 4 m tile = 512 px/m, the same density on every kit piece (lint)."},
 "trim": {"pbr": "fab_roman_limestone_wall", "world_size_m": 1.5, "target_srgb_median": [176, 170, 158],
          "note": "DEMO-ONLY dressed stone (coordinator): Quixel Roman Limestone Wall (Fab Standard License, owner's account; never in the repo or a public pack) for quoins, window and loop surrounds, string courses, the gate arch and copings. CC0 fallback: medieval_wall_01."},
 "roof": {"pbr": "roof_slate", "world_size_m": 1.5, "target_srgb_median": [86, 80, 74], "macro": {"tiles": 4, "value_jitter": 0.12, "lichen": 0.08, "streaks": 0.2, "normal_strength": 1.4},
          "note": "CC0-FIRST: the installed slate, deeper and warmer; macro breakup for distance."},
 "thatch": {"pbr": "ph_reed_roof_04", "world_size_m": 3.0, "note": "CC0-FIRST: reed thatch on lower-ward service buildings."},
 "timber": {"pbr": "timber", "world_size_m": 3.0},
}
if assign:
    # rge-material-assignment/0.1-draft (CC0-FIRST, examples/worlds/rivervale.material-assignment.json):
    # buildings.<building>.<part>.material.{set,world_size_m}, .albedo.target_srgb (0..1 sRGB,
    # texture median), roof.choice names the picked candidate. Slots it does not cover stay as above.
    a = json.load(open(assign))
    bl = a["buildings"]
    def slot(part, pbr, base):
        m = part["material"] if "material" in part else part
        out = dict(base)
        out["pbr"] = pbr
        if "world_size_m" in m:
            out["world_size_m"] = m["world_size_m"]
        t = part.get("albedo", {}).get("target_srgb")
        if isinstance(t, list):
            out["target_srgb_median"] = [round(c * 255) for c in t]
        else:
            out.pop("target_srgb_median", None)
        return out
    w = bl["castle"]["wall"]
    p['materials']['stone'] = slot(w, "castle_stone", p['materials']['stone'])
    p['materials']['stone']['note'] = ("CC0-FIRST assignment castle.wall: castle_wall_varriation (bundled castle_stone) at %s m, "
        "albedo target %s; the same tile size as the wall run (sheet v3 kit texel lint)." % (w["material"]["world_size_m"], w["albedo"]["target_srgb"]))
    d = bl["castle"]["dressed"]
    p['materials']['trim'] = slot(d, "fab_roman_limestone_wall", p['materials']['trim'])
    r = bl["castle"]["roof"]
    pick = next(c for c in r["candidates"] if r["choice"].startswith(c["set"]))
    roof = slot({"material": pick, "albedo": pick.get("albedo", {})}, pick["set"], p['materials']['roof'])
    roof.setdefault("world_size_m", 2.0)
    roof["world_size_m"] = pick.get("world_size_m", 2.0)
    roof["note"] = "CC0-FIRST roof choice: %s. Tile 2.0 m as on their sheet v3 row." % r["choice"].rstrip(".")
    p['materials']['roof'] = roof
    t = bl["outbuildings"]["roof"]
    p['materials']['thatch'] = slot(t, t["material"]["set"], p['materials']['thatch'])
    p['materials']['thatch']['note'] = "CC0-FIRST assignment outbuildings.roof: %s" % t["material"]["processing"]
    p['source']['materials'] = "CC0-FIRST material assignment %s (castle.wall, castle.dressed, castle.roof choice, outbuildings.roof); outbuildings.wall ph_castle_wall_slates is in their private review library, so outbuildings keep castle_stone" % os.environ.get("MATERIAL_ASSIGNMENT_REF", assign)
else:
    p['source']['materials'] = "CC0-FIRST material sheet v2 decision (stone castle_wall_varriation + family target, slate deeper/warmer, reed thatch on outbuildings); machine-readable assignment not yet pushed"
p['profiles']['outer']['height_m']=9.0; p['profiles']['outer']['thickness_m']=2.2
p['profiles']['inner']['height_m']=10.0; p['profiles']['inner']['thickness_m']=2.3
# Curtain section after the sources (coordinator / FREE-ASSETS 2026-11-25): parapet 0.5 m on a
# 0.25 m corbel table, walk stated explicitly (thickness - parapet + corbel), merlons 1.9 x 1.6 m,
# crenels 0.9 m, drain spouts, a seeded skyline.
for n in ('outer','inner','tower'):
    pr=p['profiles'][n]
    pr['parapet'].update(thickness_m=0.5, merlon_width_m=2.0, crenel_width_m=0.9, height_m=2.0, crenel_height_m=1.2)
    pr['skyline_jitter_m']=0.12
    pr['loops_every']=1
    if n!='tower':
        pr['walk_width_m']=round(pr['thickness_m']-pr['parapet']['thickness_m']+pr['corbels_m'][2],2)
        pr['spouts_every_m']=6.0
p['source']['curtain_section']=("Merlons 2.0 m wide, top 2.0 m above the walk, crenels 0.9 m wide and 1.2 m deep, a loop in every merlon, parapet 0.5 m on a 0.25 m corbel table, walk 1.95-2.05 m. "
 "Sources: coordinator ranges 2026-11-25 (merlons 1.8-2 m tall, 1.5-2 m wide; crenels 0.8-1.0 m; walk 1.5-2 m; parapet ~0.5 m) and FREE-ASSETS' Pembroke west curtain measurement (claude/free-assets d5b98a2, docs/research/castle-ready-made.md round 3: merlons ~2.9 m wide, crenels ~0.9 m, merlon ~1.3 m above the sill, parapet top 2-2.5 m above the walk, one ~0.8 m loop per merlon, walk 1.3-1.9 m, top 2.3-2.5 m thick). "
 "Where they differ the value is the end of the coordinator range nearest Pembroke (width 2.0, height 2.0). Not built yet: Pembroke's second, staggered row of loops ~4 m lower.")
p['wards']=[{"id":"lower","wall":"lower-curtain","level_m":20.5},{"id":"inner","wall":"inner-curtain","level_m":29.5,"inside":"lower"}]
pal=[[44.22,9.54],[47.47,10.91],[50.72,12.29],[53.97,13.67],[57.21,15.04],[70.16,20.54],[73.39,21.91],[76.62,23.28]]
p['walls']=[{"id":"palisade","profile":"palisade","inside":"left","points_m":pal}]
p['walls']+= [
 {"id":"lower-curtain","profile":"outer","closed":True,"inside":"left","points_m":O,"open_edges":[8],"access":[4.5,6.5],"walk_m":[29.5]*len(O)},
 {"id":"inner-curtain","profile":"inner","closed":True,"inside":"right","points_m":C,"access":[4.5]},
]
cone=lambda h,ov=0.4:{"kind":"cone","height_m":h,"overhang_m":ov,"material":"roof"}
def tw(i,wall,v,r,rise,roof,door=False,slits=2):
    return {"id":i,"shape":"round","wall":wall,"at_vertex":v,"radius_m":r,"projection_m":round(r-1.0 if r<=2.5 else r-0.8,2),"rise_m":rise,"roof":roof,"profile":"tower","slits":slits,"ward_door":door}
p['towers']=[
 tw("lower-n","lower-curtain",1,2.0,6,cone(6.0),True),
 tw("lower-ne","lower-curtain",4,4.0,3,cone(6.0)),
 tw("lower-se","lower-curtain",6,4.0,3,cone(6.0)),
 tw("lower-s","lower-curtain",7,2.5,5,{"kind":"crenellated"}),
 tw("lower-nw","lower-curtain",2,2.0,5,cone(6.0)),
 tw("inner-ne","inner-curtain",0,2.5,5,cone(6.5),True),
 tw("inner-n","inner-curtain",1,2.5,5,cone(6.5)),
 tw("inner-w","inner-curtain",2,3.0,6,cone(8.0)),
 tw("inner-sw","inner-curtain",3,2.5,5,{"kind":"crenellated"}),
 tw("inner-se","inner-curtain",4,2.5,5,cone(6.5),True),
]
# Gates: main gatehouse on the east wall (NE->E edge 4) over the ditch; inner gate on the crown's east face (edge 4: C5->C1), staggered; postern on the south wall.
p['gates']=[
 {"id":"main-gate","wall":"lower-curtain","at_edge":4.6,"opening":"gate","kind":"gatehouse","block_m":[15.0,8.0],"rise_m":4.0,"road":"approach","portcullis":True,"drawbridge_pit_m":[5.0,4.0]},
 {"id":"inner-gate","wall":"inner-curtain","at_edge":4.75,"opening":"gate","kind":"gateway","block_m":[3.6,5.0],"rise_m":2.0,"portcullis":True},
 {"id":"postern","wall":"lower-curtain","at_edge":6.5,"opening":"door","kind":"postern","block_m":[3.0,2.4],"rise_m":0.0},
]
# The timber barbican (a Tripo hero piece) stands in the palisade where the road passes: the
# plan places it, the kit map supplies the model (examples/arch/rivervale-castle.kitmap.json).
p['gates'].append({"id":"barbican","wall":"palisade","at_edge":4.53,"opening":"gate","kind":"gateway","block_m":[2.3,10.7],"rise_m":0.0,"road":"approach"})
p['kit_map']="rivervale-castle.kitmap.json"
p['ditches']=[{"id":"neck","points_m":[[80.5,13.0],[81.0,-12.0],[80.5,-34.0]],"width_m":6.0,"depth_m":5.0}]
p['roads']=[{"id":"approach","width_m":3.2,"max_grade_deg":12.0,"points_m":[[64.5,18.1],[95.0,23.0],[97.0,6.0],[84.0,-3.5],[77.6,-3.6]]}]
roof_g=lambda h,ov=0.3:{"kind":"gable","height_m":h,"overhang_m":ov,"material":"roof"}
B=[]
def hero_fp(i,total):
    m=HERO[i]['model_size_m']; s=total/m[1]; return [round(m[0]*s,2),round(m[2]*s,2)]
keep={"id":"keep","role":"keep","ward":"inner","at_m":[KX,KZ],"yaw_deg":KY,"footprint_m":hero_fp('keep',25.0),"height_m":25.0,"roof":{"kind":"crenellated","height_m":0.0,"overhang_m":0.3,"material":"roof"},"high_point":True,"parapet":p['profiles']['tower']['parapet'],"bartizans":4,"stair_turret":True,
 "openings":[{"opening":"window","face":"front","count":2,"storey":3},{"opening":"window","face":"left","count":1,"storey":4},{"opening":"door","face":"front","count":1,"storey":1}],"buttress_spacing_m":0.0,"material":"stone"}
B.append(keep)
c,y=against(C,2,'right',5.0,6.5,t=HT)
B.append({"id":"great-hall","role":"hall","ward":"inner","at_m":c,"yaw_deg":y,"footprint_m":[6.5,5.0],"height_m":8.0,"roof":roof_g(4.5),"against":"inner-curtain","chimneys":2,"buttress_spacing_m":0.0,
 "openings":[{"opening":"window","face":"front","count":3,"storey":0,"storey_m":3.0},{"opening":"door","face":"front","count":1}],"material":"stone"})
c,y=against(C,4,'right',5.0,6.0,t=CT,outer=True)
B.append({"id":"chapel","role":"chapel","ward":"lower","at_m":c,"yaw_deg":y,"footprint_m":[6.0,5.0],"height_m":7.0,"roof":roof_g(4.0),"against":"inner-curtain",
 "openings":[{"opening":"window","face":"back","count":2,"storey":0,"storey_m":2.5}],"material":"stone"})
c,y=against(O,2,'left',5.0,7.0,t=KT)
B.append({"id":"kitchen","role":"kitchen","ward":"lower","at_m":c,"yaw_deg":y,"footprint_m":[7.0,5.0],"height_m":5.0,"roof":dict(roof_g(3.8),material="thatch"),"against":"lower-curtain","chimneys":2,"openings":[{"opening":"door","face":"front","count":1}],"material":"stone"})
c,y=against(O,6,'left',5.0,8.0,t=0.6)
B.append({"id":"stable","role":"stable","ward":"lower","at_m":c,"yaw_deg":y,"footprint_m":[8.0,5.0],"height_m":4.5,"roof":dict(roof_g(3.4),material="thatch"),"against":"lower-curtain","openings":[{"opening":"door","face":"front","count":2}],"material":"stone"})
B.append({"id":"well","role":"well","ward":"lower","at_m":[63.0,-14.0],"yaw_deg":0.0,"footprint_m":[2.4,2.4],"height_m":1.0,"roof":roof_g(1.6,0.2),"material":"stone"})
p['buildings']=B
p['openings']['door']={"kind":"door","width_m":1.1,"height_m":2.2,"head":"round","surround_m":0.2}
p['source']['revision']="v4 (owner: castle logic): rebuilt as a spur castle on Chateau Gaillard's massing; replaces the v3 ring of wards."
json.dump(p,open('examples/arch/rivervale-castle.arch.json','w'),indent=1); open('examples/arch/rivervale-castle.arch.json','a').write('\n')
print([ (b['id'],b['at_m'],b['yaw_deg']) for b in B])
